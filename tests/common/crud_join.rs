/// Cross-dialect CRUD and join behavior.
///
/// Each dialect invokes this once after importing its prelude. Mutation results
/// are intentionally ignored because drivers expose different result metadata;
/// subsequent reads verify the persisted state instead.
macro_rules! shared_crud_join_suite {
    ($dialect:ident, $table:ident, $schema:ident) => {
        mod shared_crud_join_contract {
            use super::*;
            use drizzle::core::{
                asc, desc,
                expr::{eq, lower},
            };

            #[$table(NAME = "shared_crud_users")]
            struct SharedCrudUser {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                active: bool,
                nickname: Option<String>,
                #[column(DEFAULT = 0)]
                visits: i64,
            }

            #[$table(NAME = "shared_crud_posts")]
            struct SharedCrudPost {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = SharedCrudUser::id)]
                user_id: i32,
                title: String,
            }

            #[derive($schema)]
            struct SharedCrudJoinSchema {
                users: SharedCrudUser,
                posts: SharedCrudPost,
            }

            #[drizzle::test($dialect)]
            fn insert_select_update_and_delete(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, posts } = schema;

                db.insert(users)
                    .value(InsertSharedCrudUser::new("Alice", true).with_id(1))
                    .execute();
                db.insert(users)
                    .value(
                        InsertSharedCrudUser::new("Bob", false)
                            .with_id(2)
                            .with_nickname("Bobby"),
                    )
                    .execute();
                db.insert(posts)
                    .values([
                        InsertSharedCrudPost::new(1, "First").with_id(10),
                        InsertSharedCrudPost::new(1, "Second").with_id(11),
                    ])
                    .execute();

                let alice: SelectSharedCrudUser = db
                    .select(())
                    .from(users)
                    .r#where(eq(users.id, 1))
                    .get()
                    .expect("a row");
                assert_eq!(alice.name, "Alice");
                assert!(alice.active);
                assert_eq!(alice.nickname, None);

                db.update(users)
                    .set(
                        UpdateSharedCrudUser::default()
                            .with_name("Robert")
                            .with_active(true),
                    )
                    .r#where(eq(users.id, 2))
                    .execute();

                let robert: SelectSharedCrudUser = db
                    .select(())
                    .from(users)
                    .r#where(eq(users.id, 2))
                    .get()
                    .expect("a row");
                assert_eq!(robert.name, "Robert");
                assert!(robert.active);
                assert_eq!(robert.nickname.as_deref(), Some("Bobby"));

                db.update(users)
                    .set(
                        UpdateSharedCrudUser::default()
                            .with_visits(users.visits + 1_i64)
                            .with_nickname(lower(users.name)),
                    )
                    .r#where(eq(users.id, 2))
                    .execute();

                let visited: SelectSharedCrudUser = db
                    .select(())
                    .from(users)
                    .r#where(eq(users.id, 2))
                    .get()
                    .expect("a row");
                assert_eq!(visited.visits, 1);
                assert_eq!(visited.nickname.as_deref(), Some("robert"));

                db.delete(posts)
                    .r#where(eq(posts.title, "Second"))
                    .execute();

                let remaining_posts: Vec<SelectSharedCrudPost> = db.select(()).from(posts).all();
                assert_eq!(remaining_posts.len(), 1);
                assert_eq!(remaining_posts[0].title, "First");
            }

            #[drizzle::test($dialect)]
            fn inner_and_left_joins_decode_joined_rows(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, posts } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", true).with_id(2),
                    ])
                    .execute();
                db.insert(posts)
                    .value(InsertSharedCrudPost::new(1, "Alice's post").with_id(10))
                    .execute();

                let inner: Vec<(SelectSharedCrudUser, SelectSharedCrudPost)> = db
                    .select(())
                    .from(users)
                    .inner_join((posts, eq(posts.user_id, users.id)))
                    .all();
                assert_eq!(inner.len(), 1);
                assert_eq!(inner[0].0.name, "Alice");
                assert_eq!(inner[0].1.title, "Alice's post");

                let left: Vec<(SelectSharedCrudUser, Option<SelectSharedCrudPost>)> = db
                    .select(())
                    .from(users)
                    .left_join((posts, eq(posts.user_id, users.id)))
                    .order_by(asc(users.id))
                    .all();
                assert_eq!(left.len(), 2);
                assert_eq!(left[0].0.name, "Alice");
                assert_eq!(
                    left[0].1.as_ref().map(|post| post.title.as_str()),
                    Some("Alice's post")
                );
                assert_eq!(left[1].0.name, "Bob");
                assert!(left[1].1.is_none());
            }

            #[drizzle::test($dialect)]
            fn set_operations_compose_dialect_queries(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", true).with_id(2),
                    ])
                    .execute();

                let bob = drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                    .select(())
                    .from(users)
                    .r#where(eq(users.name, "Bob"));
                let selected: Vec<SelectSharedCrudUser> =
                    db.select(()).from(users).union_all(bob).all();
                assert_eq!(selected.len(), 3);
                assert_eq!(selected.iter().filter(|row| row.name == "Bob").count(), 2);

                let bob = drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                    .select(())
                    .from(users)
                    .r#where(eq(users.name, "Bob"));
                let union: Vec<SelectSharedCrudUser> = db.select(()).from(users).union(bob).all();
                assert_eq!(union.len(), 2);

                let bob = drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                    .select(())
                    .from(users)
                    .r#where(eq(users.name, "Bob"));
                let intersection: Vec<SelectSharedCrudUser> =
                    db.select(()).from(users).intersect(bob).all();
                assert_eq!(intersection.len(), 1);
                assert_eq!(intersection[0].name, "Bob");

                let bob = drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                    .select(())
                    .from(users)
                    .r#where(eq(users.name, "Bob"));
                let difference: Vec<SelectSharedCrudUser> =
                    db.select(()).from(users).except(bob).all();
                assert_eq!(difference.len(), 1);
                assert_eq!(difference[0].name, "Alice");
            }

            #[drizzle::test($dialect)]
            fn set_operation_operands_keep_their_own_clauses(
                db: &mut TestDb<SharedCrudJoinSchema>,
            ) {
                let SharedCrudJoinSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", true).with_id(2),
                        InsertSharedCrudUser::new("Carol", false).with_id(3),
                    ])
                    .execute();

                let qb = || drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>();

                // ORDER BY and LIMIT on the left operand belong to that operand.
                let mut first_and_bob: Vec<i32> = db
                    .select(users.id)
                    .from(users)
                    .order_by(asc(users.id))
                    .limit(1)
                    .union(
                        qb().select(users.id)
                            .from(users)
                            .r#where(eq(users.name, "Bob")),
                    )
                    .all();
                first_and_bob.sort_unstable();
                assert_eq!(first_and_bob, [1, 2]);

                // On the right operand they must not limit the whole compound.
                let mut alice_and_last: Vec<i32> = db
                    .select(users.id)
                    .from(users)
                    .r#where(eq(users.name, "Alice"))
                    .union(
                        qb().select(users.id)
                            .from(users)
                            .order_by(desc(users.id))
                            .limit(1),
                    )
                    .all();
                alice_and_last.sort_unstable();
                assert_eq!(alice_and_last, [1, 3]);

                // A compound right operand is evaluated first: {2} ∪ ({1,2,3} − {2}).
                let mut nested: Vec<i32> = db
                    .select(users.id)
                    .from(users)
                    .r#where(eq(users.id, 2))
                    .union(
                        qb().select(users.id)
                            .from(users)
                            .except(qb().select(users.id).from(users).r#where(eq(users.id, 2))),
                    )
                    .all();
                nested.sort_unstable();
                assert_eq!(nested, [1, 2, 3]);

                // A chain applies left to right, even where INTERSECT binds
                // tighter than UNION: ({1} ∪ {2}) ∩ {2}.
                let chained: Vec<i32> = db
                    .select(users.id)
                    .from(users)
                    .r#where(eq(users.id, 1))
                    .union(qb().select(users.id).from(users).r#where(eq(users.id, 2)))
                    .intersect(qb().select(users.id).from(users).r#where(eq(users.id, 2)))
                    .all();
                assert_eq!(chained, [2]);
            }

            #[drizzle::test($dialect)]
            fn rows_are_ordered_and_paged(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Dan", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", false).with_id(2),
                        InsertSharedCrudUser::new("Alice", true).with_id(3),
                        InsertSharedCrudUser::new("Carol", false).with_id(4),
                    ])
                    .execute();

                let names: Vec<String> = db
                    .select(users.name)
                    .from(users)
                    .order_by((desc(users.active), asc(users.name)))
                    .all();
                assert_eq!(names, ["Alice", "Dan", "Bob", "Carol"]);

                let names: Vec<String> = db
                    .select(users.name)
                    .from(users)
                    .order_by([asc(users.name)])
                    .limit(2)
                    .offset(1)
                    .all();
                assert_eq!(names, ["Bob", "Carol"]);

                let (limit, offset) = (
                    users.id.placeholder("limit"),
                    users.id.placeholder("offset"),
                );
                let page = db
                    .select(users.name)
                    .from(users)
                    .order_by(asc(users.name))
                    .limit(limit)
                    .offset(offset)
                    .prepare()
                    .into_owned();
                let names: Vec<String> =
                    page.all(drizzle_client!(), [limit.bind(1), offset.bind(3)]);
                assert_eq!(names, ["Dan"]);
            }

            /// The combined rows of a set operation have no table: ORDER BY
            /// names their column alone.
            #[drizzle::test($dialect)]
            fn a_set_operation_orders_and_limits_the_combined_rows(
                db: &mut TestDb<SharedCrudJoinSchema>,
            ) {
                let SharedCrudJoinSchema { users, .. } = schema;
                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", true).with_id(2),
                        InsertSharedCrudUser::new("Carol", true).with_id(3),
                    ])
                    .execute();
                let query = db
                    .select(users.name)
                    .from(users)
                    .r#where(eq(users.id, 1))
                    .union(
                        drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                            .select(users.name)
                            .from(users),
                    )
                    .order_by(desc(users.name))
                    .limit(2);
                let shape = crate::common::helpers::sql_shape(&query.to_sql().sql());
                assert!(shape.contains("ORDERBYnameDESCLIMIT"), "{shape}");
                let names: Vec<String> = query.all();
                assert_eq!(names, ["Carol", "Bob"]);
            }

            #[drizzle::test($dialect)]
            fn offset_without_limit_skips_rows(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", true).with_id(2),
                        InsertSharedCrudUser::new("Carol", false).with_id(3),
                    ])
                    .execute();

                let skipped: Vec<i32> = db.select(users.id).from(users).offset(1).all();
                assert_eq!(skipped.len(), 2);

                let carol = drizzle::$dialect::builder::QueryBuilder::new::<SharedCrudJoinSchema>()
                    .select(users.id)
                    .from(users)
                    .r#where(eq(users.id, 3));
                let compound: Vec<i32> = db
                    .select(users.id)
                    .from(users)
                    .r#where(eq(users.id, 1))
                    .union(carol)
                    .offset(1)
                    .all();
                assert_eq!(compound.len(), 1);
            }

            #[drizzle::test($dialect)]
            fn select_distinct_all_columns_expands_the_projection(
                db: &mut TestDb<SharedCrudJoinSchema>,
            ) {
                let SharedCrudJoinSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Bob", false).with_id(2),
                    ])
                    .execute();

                let stmt = db.select_distinct(()).from(users);
                let shape = crate::common::helpers::sql_shape(&stmt.to_sql().sql());
                assert!(
                    shape.starts_with("SELECTDISTINCTshared_crud_users.id,shared_crud_users.name,"),
                    "{shape}"
                );
                let mut rows: Vec<SelectSharedCrudUser> = stmt.all();
                rows.sort_by_key(|row| row.id);
                assert_eq!(rows.len(), 2);
                assert_eq!((rows[0].id, rows[0].name.as_str()), (1, "Alice"));
                assert_eq!((rows[1].id, rows[1].name.as_str()), (2, "Bob"));
            }

            #[drizzle::test($dialect)]
            fn select_distinct_collapses_duplicate_rows(db: &mut TestDb<SharedCrudJoinSchema>) {
                let SharedCrudJoinSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedCrudUser::new("Alice", true).with_id(1),
                        InsertSharedCrudUser::new("Alice", true).with_id(2),
                        InsertSharedCrudUser::new("Alice", false).with_id(3),
                        InsertSharedCrudUser::new("Bob", true).with_id(4),
                    ])
                    .execute();

                let stmt = db.select_distinct(users.name).from(users);
                assert!(
                    stmt.to_sql().sql().starts_with("SELECT DISTINCT "),
                    "{}",
                    stmt.to_sql().sql()
                );
                let names: Vec<String> = stmt.order_by(desc(users.name)).all();
                assert_eq!(names, ["Bob", "Alice"]);

                let pairs: Vec<(String, bool)> = db
                    .select_distinct((users.name, users.active))
                    .from(users)
                    .order_by((asc(users.name), users.active))
                    .all();
                assert_eq!(
                    pairs,
                    [
                        ("Alice".to_string(), false),
                        ("Alice".to_string(), true),
                        ("Bob".to_string(), true),
                    ]
                );

                let names: Vec<String> = db
                    .select_distinct(lower(users.name))
                    .from(users)
                    .order_by(lower(users.name))
                    .all();
                assert_eq!(names, ["alice", "bob"]);
            }
        }
    };
}

/// `INTERSECT ALL` / `EXCEPT ALL` for the dialects that implement bag
/// semantics (PostgreSQL, MySQL 8.0.31+). SQLite only has `UNION ALL`.
#[cfg(any(feature = "postgres", feature = "mysql"))]
macro_rules! shared_bag_set_operation_suite {
    ($dialect:ident, $table:ident, $schema:ident) => {
        mod shared_bag_set_operations {
            use super::*;
            use drizzle::core::expr::eq;

            #[$table(NAME = "shared_bag_set_users")]
            struct SharedBagSetUser {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[derive($schema)]
            struct SharedBagSetSchema {
                users: SharedBagSetUser,
            }

            #[drizzle::test($dialect)]
            fn bag_set_operations_keep_duplicates(db: &mut TestDb<SharedBagSetSchema>) {
                let SharedBagSetSchema { users, .. } = schema;

                db.insert(users)
                    .values([
                        InsertSharedBagSetUser::new("Alice").with_id(1),
                        InsertSharedBagSetUser::new("Alice").with_id(2),
                        InsertSharedBagSetUser::new("Bob").with_id(3),
                    ])
                    .execute();

                let alices = || {
                    drizzle::$dialect::builder::QueryBuilder::new::<SharedBagSetSchema>()
                        .select(users.name)
                        .from(users)
                        .r#where(eq(users.name, "Alice"))
                };

                // INTERSECT ALL keeps one row per matching pair, INTERSECT collapses them.
                let mut intersect_all: Vec<String> = db
                    .select(users.name)
                    .from(users)
                    .intersect_all(alices())
                    .all();
                intersect_all.sort();
                assert_eq!(intersect_all, ["Alice", "Alice"]);
                let intersect: Vec<String> =
                    db.select(users.name).from(users).intersect(alices()).all();
                assert_eq!(intersect, ["Alice"]);

                // EXCEPT ALL subtracts one occurrence per row on the right; EXCEPT removes all.
                let one_alice = || {
                    drizzle::$dialect::builder::QueryBuilder::new::<SharedBagSetSchema>()
                        .select(users.name)
                        .from(users)
                        .r#where(eq(users.id, 1))
                };
                let mut except_all: Vec<String> = db
                    .select(users.name)
                    .from(users)
                    .except_all(one_alice())
                    .all();
                except_all.sort();
                assert_eq!(except_all, ["Alice", "Bob"]);
                let except: Vec<String> =
                    db.select(users.name).from(users).except(one_alice()).all();
                assert_eq!(except, ["Bob"]);
            }
        }
    };
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
pub(crate) use shared_bag_set_operation_suite;
pub(crate) use shared_crud_join_suite;
