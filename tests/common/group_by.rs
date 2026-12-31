/// What a grouped query may select: anything with one value per group.
macro_rules! shared_group_by_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident) => {
        mod shared_group_by {
            use super::*;
            use drizzle::core::expr::{
                AliasExt as _, alias, and, coalesce, count, eq, exists, gt, in_subquery, lower,
                max, not_in_subquery, rank, raw_non_null, sum, upper, window,
            };

            #[$table(NAME = "shared_group_authors")]
            struct GroupAuthor {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                city: Option<String>,
            }

            #[$table(NAME = "shared_group_books")]
            struct GroupBook {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                author_id: i32,
                title: String,
            }

            #[derive($schema)]
            struct GroupSchema {
                authors: GroupAuthor,
                books: GroupBook,
            }

            #[derive($from_row, Debug)]
            #[from(GroupAuthor)]
            struct AuthorName {
                id: i32,
                #[column(GroupAuthor::name)]
                label: String,
            }

            tag!(AuthorTag, "group_author");

            macro_rules! seed {
                ($db:ident, $authors:ident, $books:ident) => {
                    result!(
                        $db.insert($authors)
                            .values([
                                InsertGroupAuthor::new("Ann").with_id(1).with_city("Oslo"),
                                InsertGroupAuthor::new("Bob").with_id(2).with_city("Rome"),
                            ])
                            .execute()
                    )?;
                    result!(
                        $db.insert($books)
                            .values([
                                InsertGroupBook::new(1, "x").with_id(1),
                                InsertGroupBook::new(1, "y").with_id(2),
                                InsertGroupBook::new(2, "z").with_id(3),
                            ])
                            .execute()
                    )?;
                };
            }

            #[drizzle::test($dialect)]
            fn expressions_over_grouped_columns(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                // Raw SQL and a computed value of the grouped column.
                let rows: Vec<(String, String, String, i64)> = result!(
                    db.select((
                        authors.name,
                        lower(authors.name),
                        raw_non_null::<_, drizzle::$dialect::types::Text>("'k'"),
                        count(books.id),
                    ))
                    .from(authors)
                    .join((books, eq(books.author_id, authors.id)))
                    .group_by(authors.name)
                    .order_by(asc(authors.name))
                    .all()
                )?;
                assert_eq!(
                    rows,
                    [
                        ("Ann".into(), "ann".into(), "k".into(), 2),
                        ("Bob".into(), "bob".into(), "k".into(), 1),
                    ]
                );

                // The grouped expression itself, next to a grouped column.
                let rows: Vec<(String, String, i64)> = result!(
                    db.select((authors.name, upper(authors.name), count(authors.id)))
                        .from(authors)
                        .group_by((authors.name, upper(authors.name)))
                        .order_by(asc(authors.name))
                        .all()
                )?;
                assert_eq!(
                    rows,
                    [
                        ("Ann".into(), "ANN".into(), 1),
                        ("Bob".into(), "BOB".into(), 1)
                    ]
                );
                let rows: Vec<(String, i64)> = result!(
                    db.select((upper(authors.name), count(authors.id)))
                        .from(authors)
                        .group_by(upper(authors.name))
                        .order_by(asc(upper(authors.name)))
                        .all()
                )?;
                assert_eq!(rows, [("ANN".into(), 1), ("BOB".into(), 1)]);
            }

            #[drizzle::test($dialect)]
            fn a_primary_key_groups_its_whole_table(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                // Computed columns of the table, and the key among other columns.
                let rows: Vec<(String, String, String)> = result!(
                    db.select((lower(authors.name), authors.name, books.title))
                        .from(authors)
                        .join((books, eq(books.author_id, authors.id)))
                        .group_by((authors.id, books.title))
                        .order_by((asc(authors.id), asc(books.title)))
                        .all()
                )?;
                assert_eq!(rows.len(), 3);
                assert_eq!(rows[0], ("ann".into(), "Ann".into(), "x".into()));

                // A subquery that reads the grouped table.
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();
                let written = qb
                    .select(count(books.id))
                    .from(books)
                    .r#where(eq(books.author_id, authors.id));
                let rows: Vec<(String, Option<i64>)> = result!(
                    db.select((authors.name, written))
                        .from(authors)
                        .group_by(authors.id)
                        .order_by(asc(authors.id))
                        .all()
                )?;
                assert_eq!(rows, [("Ann".into(), Some(2)), ("Bob".into(), Some(1))]);
            }

            #[drizzle::test($dialect)]
            fn whole_rows_of_grouped_tables(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                let stars: Vec<SelectGroupAuthor> = result!(
                    db.select(())
                        .from(authors)
                        .group_by(authors.id)
                        .order_by(asc(authors.id))
                        .all()
                )?;
                assert_eq!(stars.len(), 2);
                let listed: Vec<SelectGroupBook> = result!(
                    db.select(())
                        .from(books)
                        .group_by((books.id, books.author_id, books.title))
                        .all()
                )?;
                assert_eq!(listed.len(), 3);
                let joined: Vec<(SelectGroupAuthor, SelectGroupBook)> = result!(
                    db.select(())
                        .from(authors)
                        .join((books, eq(books.author_id, authors.id)))
                        .group_by((authors.id, books.id))
                        .all()
                )?;
                assert_eq!(joined.len(), 3);

                let a = GroupAuthor::alias::<AuthorTag>();
                let aliased: Vec<(i32, String)> = result!(
                    db.select((a.id, lower(a.name)))
                        .from(a)
                        .group_by((a.id, a.name))
                        .order_by(asc(a.id))
                        .all()
                )?;
                assert_eq!(aliased, [(1, "ann".into()), (2, "bob".into())]);
                let aliased: Vec<SelectGroupAuthor> =
                    result!(db.select(()).from(a).group_by((a.id, a.name, a.city)).all())?;
                assert_eq!(aliased.len(), 2);

                let names: Vec<AuthorName> = result!(
                    db.select(AuthorName::Select)
                        .from(authors)
                        .group_by((authors.name, authors.id))
                        .order_by(asc(authors.name))
                        .all()
                )?;
                assert_eq!((names[1].id, names[1].label.as_str()), (2, "Bob"));
            }

            /// In a subquery, the columns of the query around it have one value.
            #[drizzle::test($dialect)]
            fn a_subquery_reads_the_columns_around_it(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();

                // Next to an aggregate, and next to a grouped column.
                let counted = qb
                    .select((count(()), authors.name))
                    .from(books)
                    .r#where(eq(books.author_id, authors.id));
                let grouped = qb
                    .select((books.author_id, authors.name))
                    .from(books)
                    .group_by(books.author_id);
                let ids: Vec<i32> = result!(
                    db.select(authors.id)
                        .from(authors)
                        .r#where(and(exists(counted), exists(grouped)))
                        .order_by(asc(authors.id))
                        .all()
                )?;
                assert_eq!(ids, [1, 2]);

                // In HAVING.
                let written = qb
                    .select(books.author_id)
                    .from(books)
                    .group_by(books.author_id)
                    .having(and(eq(books.author_id, authors.id), gt(count(books.id), 1)));
                let ids: Vec<i32> = result!(
                    db.select(authors.id)
                        .from(authors)
                        .r#where(exists(written))
                        .all()
                )?;
                assert_eq!(ids, [1]);
            }

            /// Every statement around a subquery accepts one with groups.
            #[drizzle::test($dialect)]
            fn a_grouped_subquery_fits_any_statement(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();
                macro_rules! busy_authors {
                    () => {
                        qb.select(books.author_id)
                            .from(books)
                            .group_by(books.author_id)
                            .having(gt(count(books.id), 1))
                    };
                }

                // In the SELECT list of a derived table.
                tag!(Counted, "counted");
                tag!(Titles, "titles");
                let counted = qb
                    .select((
                        authors.id,
                        qb.select(count(books.id))
                            .from(books)
                            .r#where(eq(books.author_id, authors.id))
                            .group_by(books.author_id)
                            .named::<Titles>(),
                    ))
                    .from(authors)
                    .alias(Counted);
                let (id, _) = counted.fields();
                let rows: Vec<(i32, Option<i64>)> =
                    result!(db.select(()).from(counted).order_by(asc(id)).all())?;
                assert_eq!(rows, [(1, Some(2)), (2, Some(1))]);

                result!(
                    db.update(authors)
                        .set(UpdateGroupAuthor::default().with_city("Bergen"))
                        .r#where(in_subquery(authors.id, busy_authors!()))
                        .execute()
                )?;
                result!(
                    db.delete(authors)
                        .r#where(not_in_subquery(authors.id, busy_authors!()))
                        .execute()
                )?;
                let rows: Vec<(i32, Option<String>)> =
                    result!(db.select((authors.id, authors.city)).from(authors).all())?;
                assert_eq!(rows, [(1, Some("Bergen".into()))]);
            }

            /// `SELECT *` of a derived table starts a UNION like its columns.
            /// The type of a UNION must not grow faster than the UNION: 25
            /// queries would not compile in reasonable time if it doubled.
            #[drizzle::test($dialect)]
            fn a_union_has_many_queries(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();

                tag!(People, "people");
                let people = qb
                    .select((authors.id, authors.name))
                    .from(authors)
                    .alias(People);
                macro_rules! titles {
                    () => {
                        qb.select((books.id, books.title)).from(books)
                    };
                }
                macro_rules! with_5 {
                    ($query:expr) => {
                        $query
                            .union(titles!())
                            .union(titles!())
                            .union(titles!())
                            .union(titles!())
                            .union(titles!())
                    };
                }
                let mut rows: Vec<(i32, String)> = result!(
                    with_5!(with_5!(with_5!(with_5!(with_5!(
                        db.select(()).from(people)
                    )))))
                    .all()
                )?;
                rows.sort();
                assert_eq!(
                    rows.iter()
                        .map(|(id, name)| (*id, name.as_str()))
                        .collect::<Vec<_>>(),
                    [(1, "Ann"), (1, "x"), (2, "Bob"), (2, "y"), (3, "z")]
                );
            }

            /// The first query of a UNION decides what it decodes into, so it
            /// is the one that must allow NULL.
            #[drizzle::test($dialect)]
            fn a_union_starts_with_the_query_that_has_null(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                result!(
                    db.insert(authors)
                        .values([InsertGroupAuthor::new("Ann").with_id(1)])
                        .execute()
                )?;

                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();
                let mut names: Vec<(Option<String>,)> = result!(
                    db.select((books.title,))
                        .from(authors)
                        .left_join((books, eq(books.author_id, authors.id)))
                        .union(qb.select((authors.name,)).from(authors))
                        .all()
                )?;
                names.sort();
                assert_eq!(names, [(None,), (Some("Ann".into()),)]);
            }

            #[drizzle::test($dialect)]
            fn a_derived_table_groups_by_its_fields(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                tag!(Written, "written");
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();
                let written = qb
                    .select((books.author_id, books.title))
                    .from(books)
                    .alias(Written);
                let (author, title) = written.fields();
                let rows: Vec<(i32, i64)> = result!(
                    db.select((author, alias(count(title), "titles")))
                        .from(written)
                        .group_by(author)
                        .order_by(asc(author))
                        .all()
                )?;
                assert_eq!(rows, [(1, 2), (2, 1)]);
            }

            #[drizzle::test($dialect)]
            fn from_row_struct_reads_selected_columns_in_order(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                // `label` is not a column name in this result.
                let names: Vec<AuthorName> = result!(
                    db.select((authors.id, authors.name))
                        .from(authors)
                        .order_by(asc(authors.id))
                        .all()
                )?;
                assert_eq!((names[1].id, names[1].label.as_str()), (2, "Bob"));
            }

            #[drizzle::test($dialect)]
            fn groups_are_filtered_sorted_and_limited(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;

                macro_rules! titles {
                    () => {
                        db.select((books.author_id, count(books.id)))
                            .from(books)
                            .group_by(books.author_id)
                    };
                }
                let none: Vec<(i32, i64)> = titles!().all();
                assert!(none.is_empty(), "an empty table has no groups");

                // Author 1 has more books, author 2 the larger sum of ids: 3 and 7.
                seed!(db, authors, books);
                db.insert(books)
                    .value(InsertGroupBook::new(2, "w").with_id(4))
                    .execute();
                db.insert(books)
                    .value(InsertGroupBook::new(1, "v").with_id(0))
                    .execute();

                let rows: Vec<(i32, i64)> = titles!().having(gt(count(books.id), 2_i64)).all();
                assert_eq!(rows, [(1, 3)]);
                let rows: Vec<(i32, i64)> = titles!().having(gt(sum(books.id), 5)).all();
                assert_eq!(rows, [(2, 2)]);
                let rows: Vec<(i32, i64)> = titles!().having(gt(count(books.id), 9_i64)).all();
                assert!(rows.is_empty());

                let rows: Vec<(i32, i64)> = titles!().order_by(desc(sum(books.id))).all();
                assert_eq!(rows, [(2, 2), (1, 3)]);
                let rows: Vec<(i32, i64)> =
                    titles!().order_by(desc(count(books.id))).limit(1).all();
                assert_eq!(rows, [(1, 3)]);
                let rows: Vec<(i32, i64)> = titles!().limit(1).all();
                assert_eq!(rows.len(), 1);
            }

            #[drizzle::test($dialect)]
            fn window_ordered_by_an_aggregate(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                let rows: Vec<(String, i64)> = result!(
                    db.select((
                        authors.name,
                        rank().over(window().order_by(desc(count(books.id)))),
                    ))
                    .from(authors)
                    .join((books, eq(books.author_id, authors.id)))
                    .group_by(authors.name)
                    .order_by(asc(authors.name))
                    .all()
                )?;
                assert_eq!(rows, [("Ann".to_string(), 1), ("Bob".to_string(), 2)]);

                // A window function of an aggregate runs over the groups.
                let busiest: Vec<(i32, Option<i64>)> = result!(
                    db.select((books.author_id, max(count(books.id)).over(window()),))
                        .from(books)
                        .group_by(books.author_id)
                        .order_by(asc(books.author_id))
                        .all()
                )?;
                assert_eq!(busiest, [(1, Some(2)), (2, Some(2))]);
            }

            #[drizzle::test($dialect)]
            fn set_operations_sort_by_any_output(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                let qb = drizzle::$dialect::builder::QueryBuilder::new::<GroupSchema>();

                // A selector names its outputs after its fields.
                let bob = qb
                    .select(AuthorName::Select)
                    .from(authors)
                    .r#where(eq(authors.id, 2));
                let names: Vec<AuthorName> = result!(
                    db.select(AuthorName::Select)
                        .from(authors)
                        .r#where(eq(authors.id, 1))
                        .union(bob)
                        .order_by(desc(authors.name))
                        .all()
                )?;
                assert_eq!(names[0].label, "Bob");
                assert_eq!(names.len(), 2);

                // Any joined table of a star, not only the last one.
                let by_bob = qb
                    .select(())
                    .from(authors)
                    .join((books, eq(books.author_id, authors.id)))
                    .r#where(eq(authors.id, 2));
                let rows: Vec<(SelectGroupAuthor, SelectGroupBook)> = result!(
                    db.select(())
                        .from(authors)
                        .join((books, eq(books.author_id, authors.id)))
                        .r#where(eq(authors.id, 1))
                        .union(by_bob)
                        .order_by((desc(authors.city), asc(books.title)))
                        .all()
                )?;
                assert_eq!(rows.len(), 3);
            }

            #[drizzle::test($dialect)]
            fn clauses_mix_aggregates_and_grouped_columns(db: &mut TestDb<GroupSchema>) {
                let GroupSchema { authors, books } = schema;
                seed!(db, authors, books);

                let rows: Vec<(i32, i64)> = result!(
                    db.select((books.author_id, count(books.id)))
                        .from(books)
                        .group_by(books.author_id)
                        .having((gt(count(books.id), 0_i64), gt(books.author_id, 0)))
                        .order_by((desc(count(books.id)), asc(books.author_id)))
                        .all()
                )?;
                assert_eq!(rows, [(1, 2), (2, 1)]);

                // Without GROUP BY, an aggregate can still order the one row.
                let rows: Vec<i64> = result!(
                    db.select(count(books.id))
                        .from(books)
                        .order_by(desc(max(books.id)))
                        .all()
                )?;
                assert_eq!(rows, [3]);

                // An aggregate outside of the window function's call.
                let rows: Vec<(i32, i64)> = result!(
                    db.select((
                        books.id,
                        coalesce(
                            count(books.id).over(window().partition_by([books.author_id])),
                            0_i64
                        ),
                    ))
                    .from(books)
                    .order_by(asc(books.id))
                    .all()
                )?;
                assert_eq!(rows.iter().map(|row| row.1).sum::<i64>(), 5);
            }
        }
    };
}

/// `ORDER BY` terms over different columns of a table have one type. (MySQL's
/// terms keep their column, which its set operations check.)
#[cfg(any(feature = "sqlite", feature = "postgres"))]
macro_rules! shared_sort_terms_suite {
    ($dialect:ident, $table:ident, $schema:ident) => {
        mod shared_sort_terms {
            use super::*;
            use drizzle::core::expr::count;

            #[$table(NAME = "shared_sort_items")]
            struct SortItem {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                shelf: i32,
                name: String,
            }

            #[derive($schema)]
            struct SortSchema {
                items: SortItem,
            }

            #[drizzle::test($dialect)]
            fn terms_share_a_type(db: &mut TestDb<SortSchema>) {
                let SortSchema { items } = schema;
                result!(
                    db.insert(items)
                        .values([
                            InsertSortItem::new(1, "b").with_id(1),
                            InsertSortItem::new(2, "c").with_id(2),
                            InsertSortItem::new(1, "a").with_id(3),
                        ])
                        .execute()
                )?;

                let ids: Vec<(i32,)> = result!(
                    db.select((items.id,))
                        .from(items)
                        .order_by((desc(items.shelf), asc(items.name)))
                        .all()
                )?;
                assert_eq!(ids, [(2,), (3,), (1,)]);

                for (by_name, first) in [(true, 3), (false, 2)] {
                    let order = if by_name {
                        asc(items.name).erased()
                    } else {
                        desc(items.shelf).erased()
                    };
                    let ids: Vec<(i32,)> =
                        result!(db.select((items.id,)).from(items).order_by(order).all())?;
                    assert_eq!(ids[0].0, first);
                }

                // An aggregate and a column.
                for (by_count, first) in [(true, 1), (false, 2)] {
                    let order = if by_count {
                        desc(count(items.id)).erased()
                    } else {
                        desc(items.shelf).erased()
                    };
                    let shelves: Vec<(i32,)> = result!(
                        db.select((items.shelf,))
                            .from(items)
                            .group_by(items.shelf)
                            .order_by(order)
                            .all()
                    )?;
                    assert_eq!(shelves[0].0, first);
                }
            }
        }
    };
}

pub(crate) use shared_group_by_suite;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) use shared_sort_terms_suite;
