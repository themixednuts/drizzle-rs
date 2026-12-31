/// Clause combinations that every dialect accepts, run on its database.
macro_rules! shared_clause_suite {
    ($dialect:ident, $table:ident, $schema:ident, $insert_value:ident) => {
        mod shared_clauses {
            use super::*;
            use drizzle::core::expr::{
                AliasExt as _, alias, and, concat, count, eq, gt, is_distinct_from,
                lag_with_default, lower, max, ne, row_number, substr, window,
            };
            use drizzle::core::{asc, desc, using};

            tag!(Totals, "clause_totals");
            tag!(Everyone, "clause_everyone");
            tag!(Total, "total");
            tag!(Mate, "mate");

            #[$table(NAME = "clause_users")]
            struct ClauseUser {
                #[column(PRIMARY, DEFAULT = 0)]
                user_id: i32,
                name: String,
                team: i32,
            }

            #[$table(NAME = "clause_posts")]
            struct ClausePost {
                #[column(PRIMARY, DEFAULT = 0)]
                post_id: i32,
                #[column(REFERENCES = ClauseUser::user_id)]
                user_id: i32,
                title: String,
            }

            #[derive($schema)]
            struct ClauseSchema {
                users: ClauseUser,
                posts: ClausePost,
            }

            /// A column one row omits takes its default there, whatever the
            /// other rows set.
            #[drizzle::test($dialect)]
            fn rows_may_omit_different_columns(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 7).with_user_id(5),
                        InsertClauseUser::new("Bob", 8).with_user_id($insert_value::Omit),
                    ])
                    .execute();
                let rows: Vec<(i32, String, i32)> = db
                    .select((users.user_id, users.name, users.team))
                    .from(users)
                    .order_by(users.name)
                    .all();
                // SQLite gives an INTEGER primary key the next id, whatever
                // default it declares.
                let next = if stringify!($dialect) == "sqlite" {
                    6
                } else {
                    0
                };
                assert_eq!(
                    rows,
                    [(5, "Ada".to_string(), 7), (next, "Bob".to_string(), 8)]
                );
            }

            /// A CTE is a join source, and an outer join makes its columns
            /// nullable.
            #[drizzle::test($dialect)]
            fn a_cte_joins_like_a_table(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let totals = db
                    .select((posts.user_id, count(posts.post_id).named::<Total>()))
                    .from(posts)
                    .group_by(posts.user_id)
                    .into_cte(Totals);
                let (owner, total) = totals.fields();

                let rows: Vec<(String, Option<i64>)> = db
                    .with(&totals)
                    .select((users.name, total))
                    .from(users)
                    .left_join((&totals, eq(owner, users.user_id)))
                    .order_by(users.user_id)
                    .all();
                assert_eq!(
                    rows,
                    [
                        ("Ada".to_string(), Some(2)),
                        ("Bob".to_string(), Some(1)),
                        ("Cleo".to_string(), None),
                    ]
                );

                // A CTE of a whole table keeps its column names and its model.
                let everyone = db.select(()).from(users).into_cte(Everyone);
                let rows: Vec<SelectClauseUser> = db
                    .with(&everyone)
                    .select(())
                    .from(&everyone)
                    .r#where(gt(everyone.user_id, 1))
                    .order_by(everyone.name)
                    .all();
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].name, "Bob");
            }

            /// Only a select list names an expression.
            #[drizzle::test($dialect)]
            fn a_named_expression_is_itself_in_other_clauses(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 7).with_user_id(1),
                        InsertClauseUser::new("Bob", 9).with_user_id(2),
                    ])
                    .execute();
                let team = alias(users.team, "t");
                let rows: Vec<(i32, i64)> = db
                    .select((team, count(users.user_id).named::<Total>()))
                    .from(users)
                    .r#where(gt(team, 1))
                    .group_by(team)
                    .having(eq(count(users.user_id).named::<Total>(), 1))
                    .order_by((desc(count(users.user_id).named::<Total>()), desc(team)))
                    .all();
                assert_eq!(rows, [(9, 1), (7, 1)]);
                let rows: Vec<i64> = db
                    .select(row_number().over(window().partition_by([team]).order_by(team)))
                    .from(users)
                    .order_by(team)
                    .all();
                assert_eq!(rows, [1, 1]);
            }

            /// A row can have an expression that the database computes.
            #[drizzle::test($dialect)]
            fn an_insert_model_takes_expressions(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new(lower("ADA"), 7).with_user_id(1),
                        InsertClauseUser::new(concat("B", "ob"), 9).with_user_id(2),
                    ])
                    .execute();
                let rows: Vec<(i32, String)> = db
                    .select((users.user_id, users.name))
                    .from(users)
                    .order_by(users.user_id)
                    .all();
                assert_eq!(rows, [(1, "ada".to_owned()), (2, "Bob".to_owned())]);
            }

            /// A bound value is the same in each clause, though it has a
            /// placeholder in each.
            #[drizzle::test($dialect)]
            fn a_computed_group_with_a_value(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 7).with_user_id(1),
                        InsertClauseUser::new("ada", 9).with_user_id(2),
                        InsertClauseUser::new("Bob", 9).with_user_id(3),
                    ])
                    .execute();
                let key = || concat(lower(users.name), "!");
                let rows: Vec<(i64, String)> = db
                    .select((count(users.user_id), key().alias("k")))
                    .from(users)
                    .group_by(key())
                    .order_by(desc(key()))
                    .all();
                assert_eq!(rows, [(1, "bob!".to_owned()), (2, "ada!".to_owned())]);
                let rows: Vec<(String,)> = db
                    .select_distinct((key(),))
                    .from(users)
                    .order_by([asc(key())])
                    .all();
                assert_eq!(rows, [("ada!".to_owned(),), ("bob!".to_owned(),)]);
            }

            /// The FROM of `IS DISTINCT FROM` is not where the select list
            /// ends.
            #[drizzle::test($dialect)]
            fn a_computed_group_after_a_null_safe_condition(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 7).with_user_id(1),
                        InsertClauseUser::new("Bob", 9).with_user_id(2),
                    ])
                    .execute();
                let key = || concat(lower(users.name), "!");
                let rows: Vec<(String,)> = db
                    .select((key(),))
                    .from(users)
                    .r#where(is_distinct_from(users.name, "Bob"))
                    .group_by(key())
                    .all();
                assert_eq!(rows, [("ada!".to_owned(),)]);
            }

            /// Several expressions of a DISTINCT selection may read the column
            /// that orders it.
            #[drizzle::test($dialect)]
            fn a_distinct_selection_reads_a_column_twice(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Cleo", 7).with_user_id(1),
                        InsertClauseUser::new("Bob", 9).with_user_id(2),
                    ])
                    .execute();
                db.insert(posts)
                    .value(InsertClausePost::new(1, "one").with_post_id(1))
                    .execute();
                let rows: Vec<(String, String)> = db
                    .select_distinct((users.name, lower(users.name)))
                    .from(users)
                    .order_by(users.name)
                    .all();
                assert_eq!(rows[0], ("Bob".to_owned(), "bob".to_owned()));
                let rows: Vec<(String, i64)> = db
                    .select_distinct((users.name, row_number().over(window().order_by(users.name))))
                    .from(users)
                    .order_by(users.name)
                    .all();
                assert_eq!(rows, [("Bob".to_owned(), 1), ("Cleo".to_owned(), 2)]);
                let rows: Vec<(i32, i32, String)> = db
                    .select_distinct((users.user_id, posts.user_id, posts.title))
                    .from(users)
                    .inner_join((posts, eq(users.user_id, posts.user_id)))
                    .order_by((posts.title, users.user_id))
                    .all();
                assert_eq!(rows, [(1, 1, "one".to_owned())]);
            }

            /// DISTINCT comes after GROUP BY, whose aggregates can order the
            /// rows.
            #[drizzle::test($dialect)]
            fn a_distinct_selection_of_groups(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 1).with_user_id(1),
                        InsertClauseUser::new("Bob", 1).with_user_id(2),
                        InsertClauseUser::new("Cleo", 2).with_user_id(3),
                        InsertClauseUser::new("Cleo", 3).with_user_id(4),
                    ])
                    .execute();
                let rows: Vec<(i32, i64)> = db
                    .select_distinct((users.team, count(users.user_id)))
                    .from(users)
                    .group_by((users.team, users.name))
                    .having(ne(users.name, "Zoe"))
                    .order_by((desc(count(users.user_id)), users.team))
                    .all();
                assert_eq!(rows, [(1, 1), (2, 1), (3, 1)]);
            }

            /// The key of an aliased table determines its other columns, as
            /// that of the table itself does.
            #[drizzle::test($dialect)]
            fn an_aliased_table_is_grouped_by_its_key(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 1).with_user_id(1),
                        InsertClauseUser::new("Bob", 1).with_user_id(2),
                    ])
                    .execute();
                db.insert(posts)
                    .values([
                        InsertClausePost::new(1, "one").with_post_id(1),
                        InsertClausePost::new(1, "two").with_post_id(2),
                    ])
                    .execute();
                let mate = ClauseUser::alias::<Mate>();
                let rows: Vec<(i32, String, i32, i64)> = db
                    .select((mate.user_id, mate.name, mate.team, count(posts.post_id)))
                    .from(mate)
                    .left_join((posts, eq(mate.user_id, posts.user_id)))
                    .group_by(mate.user_id)
                    .having(gt(mate.team, 0))
                    .order_by(mate.name)
                    .all();
                assert_eq!(
                    rows,
                    [(1, "Ada".to_owned(), 1, 2), (2, "Bob".to_owned(), 1, 0)]
                );
            }

            /// The rows of a CTE may repeat a key, but grouping by every
            /// column that is read is fine. An alias can be generic.
            #[drizzle::test($dialect)]
            fn a_cte_is_grouped_by_each_column(db: &mut TestDb<ClauseSchema>) {
                fn named<T: drizzle::core::Tag>() -> ClauseUserAlias<T> {
                    ClauseUser::alias::<T>()
                }

                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 1).with_user_id(1),
                        InsertClauseUser::new("Bob", 1).with_user_id(2),
                    ])
                    .execute();
                db.insert(posts)
                    .values([InsertClausePost::new(1, "one").with_post_id(1)])
                    .execute();
                let everyone = db.select(()).from(users).into_cte(Everyone);
                let mate = named::<Mate>();
                let rows: Vec<(i32, String, i64)> = db
                    .with(&everyone)
                    .select((everyone.user_id, everyone.name, count(mate.user_id)))
                    .from(&everyone)
                    .join((mate, eq(everyone.team, mate.team)))
                    .join((posts, eq(everyone.user_id, posts.user_id)))
                    .group_by((everyone.user_id, everyone.name))
                    .all();
                assert_eq!(rows, [(1, "Ada".to_owned(), 2)]);
            }

            /// Each alias of a table has its own columns to order by.
            #[drizzle::test($dialect)]
            fn a_distinct_selection_of_a_self_join(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertClauseUser::new("Ada", 1).with_user_id(1),
                        InsertClauseUser::new("Bob", 1).with_user_id(2),
                    ])
                    .execute();
                let mate = ClauseUser::alias::<Mate>();
                let rows: Vec<(String, String)> = db
                    .select_distinct((users.name, mate.name))
                    .from(users)
                    .join((mate, eq(users.team, mate.team)))
                    .order_by((desc(mate.name), users.name))
                    .all();
                let expected = [
                    ("Ada", "Bob"),
                    ("Bob", "Bob"),
                    ("Ada", "Ada"),
                    ("Bob", "Ada"),
                ]
                .map(|(user, mate)| (user.to_owned(), mate.to_owned()));
                assert_eq!(rows, expected);
            }

            /// An alias names a selected expression; an operand has none.
            #[drizzle::test($dialect)]
            fn an_operand_has_no_alias(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, .. } = schema;
                db.insert(users)
                    .value(InsertClauseUser::new("Ada", 7).with_user_id(1))
                    .execute();
                let name = || users.name.alias("n");
                let rows: Vec<(String, String)> = db
                    .select((concat(name(), "!"), lower(name()).alias("l")))
                    .from(users)
                    .all();
                assert_eq!(rows, [("Ada!".to_owned(), "ada".to_owned())]);
                let team = || users.team.alias("t");
                let rows: Vec<(i64, Option<String>)> =
                    db.select((count(name()), max(name()))).from(users).all();
                assert_eq!(rows, [(1, Some("Ada".to_owned()))]);
                let rows: Vec<(i32, String, String)> = db
                    .select((
                        lag_with_default(team(), 1, 0).over(window().order_by(team())),
                        substr(name(), 1, users.user_id.alias("i")),
                        users.name.alias("first").alias("second"),
                    ))
                    .from(users)
                    .all();
                assert_eq!(rows, [(0, "A".to_owned(), "Ada".to_owned())]);
            }

            /// `select(())` reads every column of joined CTEs and derived
            /// tables, also when USING merges the shared column.
            #[drizzle::test($dialect)]
            fn a_star_includes_ctes_and_derived_tables(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .value(InsertClauseUser::new("Ada", 4).with_user_id(1))
                    .execute();
                db.insert(posts)
                    .value(InsertClausePost::new(1, "one").with_post_id(9))
                    .execute();
                fn check((user, post): &(SelectClauseUser, SelectClausePost)) {
                    assert_eq!((user.user_id, user.name.as_str(), user.team), (1, "Ada", 4));
                    assert_eq!((post.post_id, post.user_id), (9, 1));
                    assert_eq!(post.title, "one");
                }

                let everyone = db.select(()).from(users).into_cte(Everyone);
                let rows: Vec<(SelectClausePost, SelectClauseUser)> = db
                    .with(&everyone)
                    .select(())
                    .from(posts)
                    .join((&everyone, eq(everyone.user_id, posts.user_id)))
                    .all();
                let [(post, user)] = <[_; 1]>::try_from(rows).expect("one row");
                check(&(user, post));

                let rows: Vec<(SelectClauseUser, SelectClausePost)> = db
                    .with(&everyone)
                    .select(())
                    .from(&everyone)
                    .join((posts, using(posts.user_id)))
                    .all();
                check(&rows[0]);

                let derived = db.select(()).from(users).alias(Everyone);
                let rows: Vec<(SelectClauseUser, SelectClausePost)> = db
                    .select(())
                    .from(derived)
                    .join((posts, using(posts.user_id)))
                    .all();
                check(&rows[0]);
            }

            /// A comment before a subquery keeps the subquery's parentheses.
            #[drizzle::test($dialect)]
            fn a_commented_subquery_is_an_operand(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .value(InsertClauseUser::new("Ada", 4).with_user_id(1))
                    .execute();
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<ClauseSchema>();
                let written = qb.select(count(posts.post_id)).from(posts).comment("posts");
                let rows: Vec<(i32, Option<i64>)> =
                    db.select((users.user_id, written)).from(users).all();
                assert_eq!(rows, [(1, Some(0))]);
            }

            /// UPDATE and DELETE follow WITH on a handle's builder too.
            #[drizzle::test($dialect)]
            fn with_leads_into_update_and_delete(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let everyone = db.select(()).from(users).into_cte(Everyone);
                db.with(&everyone)
                    .update(posts)
                    .set(UpdateClausePost::default().with_title("new"))
                    .r#where(eq(posts.post_id, 1))
                    .execute();
                db.with(&everyone)
                    .delete(posts)
                    .r#where(eq(posts.post_id, 2))
                    .execute();

                let titles: Vec<String> = db
                    .select(posts.title)
                    .from(posts)
                    .order_by(posts.post_id)
                    .all();
                assert_eq!(titles, ["new", "three"]);
            }

            #[drizzle::test($dialect)]
            fn joins_match_columns_by_name(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let expected = [
                    ("Ada".to_string(), "one".to_string()),
                    ("Ada".to_string(), "two".to_string()),
                    ("Bob".to_string(), "three".to_string()),
                ];
                let rows: Vec<(String, String)> = db
                    .select((users.name, posts.title))
                    .from(users)
                    .join((posts, using(posts.user_id)))
                    .order_by(posts.post_id)
                    .all();
                assert_eq!(rows, expected);

                // `user_id` is the only column the tables share.
                let rows: Vec<(String, String)> = db
                    .select((users.name, posts.title))
                    .from(users)
                    .join(natural(posts))
                    .order_by(posts.post_id)
                    .all();
                assert_eq!(rows, expected);

                let rows: Vec<(String, Option<String>)> = db
                    .select((users.name, posts.title))
                    .from(users)
                    .left_join((posts, using(posts.user_id)))
                    .r#where(eq(users.user_id, 3))
                    .all();
                assert_eq!(rows, [("Cleo".to_string(), None)]);
            }

            /// LIMIT and OFFSET may follow any clause before them.
            #[drizzle::test($dialect)]
            fn limit_and_offset_need_no_other_clause(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let joined: Vec<(String, String)> = db
                    .select((users.name, posts.title))
                    .from(users)
                    .join(posts)
                    .limit(2)
                    .all();
                assert_eq!(joined.len(), 2);

                let joined: Vec<(String, String)> = db
                    .select((users.name, posts.title))
                    .from(users)
                    .join(posts)
                    .offset(2)
                    .all();
                assert_eq!(joined.len(), 1);

                let grouped: Vec<(i32, i64)> = db
                    .select((users.team, count(users.user_id)))
                    .from(users)
                    .group_by(users.team)
                    .having(gt(count(users.user_id), 0))
                    .offset(1)
                    .all();
                assert_eq!(grouped.len(), 1);
            }

            /// Each query of a compound may group its own rows, and ORDER BY
            /// sorts by the output columns.
            #[drizzle::test($dialect)]
            fn grouped_queries_combine(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let teams = db
                    .select((users.team, count(users.user_id)))
                    .from(users)
                    .group_by(users.team)
                    .detach();
                let rows: Vec<(i32, i64)> = db
                    .select((posts.user_id, count(posts.post_id)))
                    .from(posts)
                    .group_by(posts.user_id)
                    .having(gt(count(posts.post_id), 1))
                    .union_all(teams)
                    .order_by(desc(posts.user_id))
                    .limit(2)
                    .all();
                assert_eq!(rows, [(2, 1), (1, 2)]);

                let posts_too = db.select(posts.title).from(posts).detach();
                let names: Vec<String> = db
                    .select(alias(users.name, "label"))
                    .from(users)
                    .union(posts_too)
                    .order_by(output_alias("label"))
                    .limit(3)
                    .offset(1)
                    .all();
                assert_eq!(names.len(), 3);
            }

            /// The direction of a term chosen at run time.
            #[drizzle::test($dialect)]
            fn erased_terms_share_a_type(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                for (by_team, first) in [(true, "Cleo"), (false, "Ada")] {
                    let mut terms = vec![asc(users.name).erased()];
                    if by_team {
                        terms.insert(0, desc(users.team).erased());
                    }
                    let names: Vec<String> =
                        db.select(users.name).from(users).order_by(terms).all();
                    assert_eq!(names[0], first);
                }
            }

            /// A condition may use the columns of every joined source.
            #[drizzle::test($dialect)]
            fn conditions_read_every_joined_source(db: &mut TestDb<ClauseSchema>) {
                let ClauseSchema { users, posts } = schema;
                db.insert(users)
                    .values(
                        [("Ada", 1), ("Bob", 1), ("Cleo", 2)]
                            .into_iter()
                            .zip(1..)
                            .map(|((name, team), id)| {
                                InsertClauseUser::new(name, team).with_user_id(id)
                            }),
                    )
                    .execute();
                db.insert(posts)
                    .values(
                        [(1, "one"), (1, "two"), (2, "three")]
                            .into_iter()
                            .zip(1..)
                            .map(|((user, title), id)| {
                                InsertClausePost::new(user, title).with_post_id(id)
                            }),
                    )
                    .execute();

                let rows: Vec<String> = db
                    .select(posts.title)
                    .from(users)
                    .join((
                        posts,
                        and(eq(posts.user_id, users.user_id), eq(users.name, "Ada")),
                    ))
                    .order_by((desc(posts.post_id), users.name))
                    .all();
                assert_eq!(rows, ["two", "one"]);
            }
        }
    };
}
pub(crate) use shared_clause_suite;
