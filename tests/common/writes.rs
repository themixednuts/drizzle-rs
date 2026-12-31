/// What inserts and updates store, from values, references and queries.
macro_rules! shared_write_suite {
    ($dialect:ident, $table:ident, $schema:ident) => {
        mod shared_writes {
            use super::*;
            use drizzle::core::expr::{and, eq, gte, in_array, like, lte};
            #[allow(unused_imports)]
            use $crate::common::helpers::AffectedRows;
            use $crate::common::helpers::sql_shape;

            #[$table(NAME = "write_rows")]
            struct Row {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                age: Option<i32>,
            }

            #[$table(NAME = "write_copies")]
            struct Copy {
                #[column(DEFAULT = 7)]
                id: i32,
                name: String,
                age: Option<i32>,
            }

            #[$table(NAME = "write_options")]
            struct Options {
                name: String,
                nickname: Option<String>,
                #[column(DEFAULT = 3)]
                level: Option<i32>,
            }

            #[derive($schema)]
            struct WriteSchema {
                rows: Row,
                copies: Copy,
                options: Options,
            }

            #[drizzle::test($dialect)]
            fn any_text_round_trips(db: &mut TestDb<WriteSchema>) {
                let WriteSchema { rows, .. } = schema;
                let names = [
                    "O'Brien",
                    "Hello \"World\"",
                    "Line1\nLine2",
                    "Tab\there",
                    "back\\slash `tick` $1 ? :name",
                    "Emoji 🎉",
                    "",
                ];
                let inserted = db
                    .insert(rows)
                    .values(
                        (1..)
                            .zip(names)
                            .map(|(id, name)| InsertRow::new(name).with_id(id)),
                    )
                    .execute();
                assert_eq!(inserted.affected_rows(), 7);

                let stored: Vec<String> = db.select(rows.name).from(rows).order_by(rows.id).all();
                assert_eq!(stored, names);
                let found: Vec<i32> = db
                    .select(rows.id)
                    .from(rows)
                    .r#where(eq(rows.name, names[1]))
                    .all();
                assert_eq!(found, [2]);
            }

            #[drizzle::test($dialect)]
            fn a_large_batch_is_one_statement(db: &mut TestDb<WriteSchema>) {
                let WriteSchema { rows, .. } = schema;
                let names: Vec<String> = (0..100).map(|i| format!("User {i}")).collect();
                let inserted = db
                    .insert(rows)
                    .values(
                        (0..)
                            .zip(&names)
                            .map(|(id, name)| InsertRow::new(name.as_str()).with_id(id)),
                    )
                    .execute();
                assert_eq!(inserted.affected_rows(), 100);
                let stored: Vec<String> = db.select(rows.name).from(rows).order_by(rows.id).all();
                assert_eq!(stored, names);
            }

            /// `None` leaves a column to its default without a change of the
            /// row's type, so the rows of one insert may name different columns.
            #[drizzle::test($dialect)]
            fn rows_line_up_when_they_omit_different_columns(db: &mut TestDb<WriteSchema>) {
                let WriteSchema { options, .. } = schema;
                let insert = db.insert(options).values([
                    InsertOptions::new("a")
                        .with_nickname(Some("A".to_string()))
                        .with_level(None::<i32>),
                    InsertOptions::new("b")
                        .with_nickname(None::<String>)
                        .with_level(Some(9)),
                ]);
                // SQLite has no DEFAULT in VALUES.
                if stringify!($dialect) != "sqlite" {
                    assert_eq!(
                        sql_shape(&insert.to_sql().sql()),
                        "INSERTINTOwrite_options(name,nickname,level)\
                         VALUES(?,?,DEFAULT),(?,DEFAULT,?)"
                    );
                }
                insert.execute();
                let stored: Vec<(String, Option<String>, Option<i32>)> = db
                    .select((options.name, options.nickname, options.level))
                    .from(options)
                    .order_by(options.name)
                    .all();
                assert_eq!(
                    stored,
                    [
                        ("a".to_string(), Some("A".to_string()), Some(3)),
                        ("b".to_string(), None, Some(9)),
                    ]
                );
            }

            /// Tables and columns are accepted by reference.
            #[drizzle::test($dialect)]
            fn statements_take_references(db: &mut TestDb<WriteSchema>) {
                let rows = &schema.rows;
                db.insert(rows)
                    .values([InsertRow::new("Ada").with_id(1)])
                    .execute();
                let stored: Vec<(i32, String)> = db
                    .select((rows.id, rows.name))
                    .from(rows)
                    .r#where(eq(&rows.name, "Ada"))
                    .all();
                assert_eq!(stored, [(1, "Ada".to_string())]);
            }

            #[drizzle::test($dialect)]
            fn an_insert_copies_what_a_query_selects(db: &mut TestDb<WriteSchema>) {
                let WriteSchema { rows, copies, .. } = schema;
                let qb = || drizzle::$dialect::builder::QueryBuilder::new::<WriteSchema>();
                db.insert(rows)
                    .values([
                        InsertRow::new("Ada").with_id(1).with_age(30),
                        InsertRow::new("Bob").with_id(2).with_age(40),
                    ])
                    .execute();

                // The columns not named take their defaults.
                let named = db.insert(&copies).columns(copies.name).select(
                    qb().select(rows.name).from(rows).r#where(eq(rows.id, 2)),
                );
                assert_eq!(
                    sql_shape(&named.to_sql().sql()),
                    "INSERTINTOwrite_copies(name)SELECTwrite_rows.nameFROMwrite_rowsWHEREwrite_rows.id=?"
                );
                let changed = named.execute();
 assert_eq!(changed.affected_rows(), 1);
                let two = db
                    .insert(copies)
                    .columns((copies.name, copies.id))
                    .select(qb().select((rows.name, rows.id)).from(rows).r#where(eq(rows.id, 1)));
                let changed = two.execute();
 assert_eq!(changed.affected_rows(), 1);

                // Without `columns`, the statement still names every one.
                let every = db.insert(copies).select(
                    qb().select((rows.id, rows.name, rows.age))
                        .from(rows)
                        .r#where(eq(rows.id, 2)),
                );
                assert_eq!(
                    sql_shape(&every.to_sql().sql()),
                    "INSERTINTOwrite_copies(id,name,age)\
                     SELECTwrite_rows.id,write_rows.name,write_rows.ageFROMwrite_rows\
                     WHEREwrite_rows.id=?"
                );
                let changed = every.execute();
 assert_eq!(changed.affected_rows(), 1);

                let copied: Vec<(i32, String, Option<i32>)> = db
                    .select((copies.id, copies.name, copies.age))
                    .from(copies)
                    .order_by(copies.id)
                    .all();
                assert_eq!(
                    copied,
                    [
                        (1, "Ada".to_string(), None),
                        (2, "Bob".to_string(), Some(40)),
                        (7, "Bob".to_string(), None),
                    ]
                );
            }

            #[drizzle::test($dialect)]
            fn an_update_changes_the_rows_it_matches(db: &mut TestDb<WriteSchema>) {
                let WriteSchema { rows, .. } = schema;
                db.insert(rows)
                    .values([
                        InsertRow::new("test_one").with_id(1).with_age(16),
                        InsertRow::new("test_two").with_id(2).with_age(25),
                        InsertRow::new("other").with_id(3).with_age(70),
                    ])
                    .execute();

                macro_rules! update {
                    ($update:expr, $condition:expr) => {
                        result!(db.update(rows).set($update).r#where($condition).execute())?
                            .affected_rows()
                    };
                }
                let named = |name: &'static str| UpdateRow::default().with_name(name);
                assert_eq!(update!(named("adult"), and(gte(rows.age, 18), lte(rows.age, 65))), 1);
                assert_eq!(update!(named("young"), like(rows.name, "test%")), 1);
                assert_eq!(
                    update!(
                        UpdateRow::default().with_age(99),
                        in_array(rows.name, ["other", "young"])
                    ),
                    2
                );
                assert_eq!(update!(named("nobody"), eq(rows.name, "missing")), 0);

                let stored: Vec<(String, Option<i32>)> = db
                    .select((rows.name, rows.age))
                    .from(rows)
                    .order_by(rows.id)
                    .all();
                assert_eq!(
                    stored,
                    [
                        ("young".to_string(), Some(99)),
                        ("adult".to_string(), Some(25)),
                        ("other".to_string(), Some(99)),
                    ]
                );
            }
        }
    };
}

/// `ON CONFLICT` and `RETURNING`, which MySQL has neither of.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
macro_rules! shared_upsert_suite {
    ($dialect:ident, $table:ident, $schema:ident, $index:ident, $from_row:ident) => {
        mod shared_upserts {
            use super::*;
            use drizzle::core::expr::{eq, excluded, gt, neq};
            #[allow(unused_imports)]
            use $crate::common::helpers::AffectedRows;
            use $crate::common::helpers::sql_shape;

            #[$table(NAME = "upsert_rows")]
            struct Row {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(DEFAULT = "x")]
                name: String,
            }

            #[$index(unique, where = "name <> ''")]
            struct NamedRowIdx(Row::name);

            // Without a key, so that every row may take the defaults.
            #[$table(NAME = "upsert_defaults")]
            struct DefaultRow {
                #[column(DEFAULT = 5)]
                number: i32,
                #[column(DEFAULT = "x")]
                label: String,
            }

            #[derive($from_row, Debug)]
            #[from(Row)]
            struct ReturnedName {
                name: String,
            }

            #[derive($schema)]
            struct UpsertSchema {
                rows: Row,
                named_row_idx: NamedRowIdx,
                defaults: DefaultRow,
            }

            #[drizzle::test($dialect)]
            fn a_conflict_leaves_or_updates_the_stored_row(db: &mut TestDb<UpsertSchema>) {
                let UpsertSchema { rows, .. } = schema;
                db.insert(rows)
                    .value(InsertRow::new().with_id(1).with_name("stored"))
                    .execute();

                // Runs an insert of (1, "proposed") and gives the affected
                // rows, the SQL after VALUES and the name it leaves.
                macro_rules! upsert {
                    (|$insert:ident| $statement:expr) => {{
                        let $insert = db
                            .insert(rows)
                            .value(InsertRow::new().with_id(1).with_name("proposed"));
                        let statement = $statement;
                        let shape = sql_shape(&statement.to_sql().sql());
                        let clause = shape
                            .strip_prefix("INSERTINTOupsert_rows(id,name)VALUES(?,?)")
                            .unwrap_or(&shape)
                            .to_string();
                        let affected = result!(statement.execute())?.affected_rows();
                        let name: Option<String> = result!(db.select(rows.name).from(rows).get())?;
                        (affected, clause, name.expect("a row"))
                    }};
                }
                let set = |name: &'static str| UpdateRow::default().with_name(name);
                let expect = |affected: u64, clause: &str, name: &str| {
                    (affected, clause.to_string(), name.to_string())
                };
                assert_eq!(
                    upsert!(|insert| insert.on_conflict_do_nothing()),
                    expect(0, "ONCONFLICTDONOTHING", "stored")
                );
                assert_eq!(
                    upsert!(|insert| insert.on_conflict(rows.id).do_nothing()),
                    expect(0, "ONCONFLICT(id)DONOTHING", "stored")
                );
                assert_eq!(
                    upsert!(|insert| insert
                        .on_conflict(rows.id)
                        .do_update(set("never"))
                        .r#where(gt(rows.id, 1_000))),
                    expect(
                        0,
                        "ONCONFLICT(id)DOUPDATESETname=?WHEREupsert_rows.id>?",
                        "stored"
                    )
                );
                assert_eq!(
                    upsert!(|insert| insert
                        .on_conflict(rows.id)
                        .do_update(set("gated"))
                        .r#where(gt(rows.id, 0))),
                    expect(
                        1,
                        "ONCONFLICT(id)DOUPDATESETname=?WHEREupsert_rows.id>?",
                        "gated"
                    )
                );
                assert_eq!(
                    upsert!(|insert| insert.on_conflict(rows.id).do_update(set("updated"))),
                    expect(1, "ONCONFLICT(id)DOUPDATESETname=?", "updated")
                );
                assert_eq!(
                    upsert!(|insert| insert
                        .on_conflict(rows.id)
                        .do_update(UpdateRow::default().with_name(excluded(rows.name)))),
                    expect(1, "ONCONFLICT(id)DOUPDATESETname=EXCLUDED.name", "proposed")
                );

                let returned: Vec<(i32, String)> = db
                    .insert(rows)
                    .value(InsertRow::new().with_id(1).with_name("returned"))
                    .on_conflict(rows.id)
                    .do_update(UpdateRow::default().with_name(excluded(rows.name)))
                    .returning((rows.id, rows.name))
                    .all();
                assert_eq!(returned, [(1, "returned".to_string())]);
            }

            /// A partial index brings its own predicate to the conflict target.
            #[drizzle::test($dialect)]
            fn a_partial_index_is_a_conflict_target(db: &mut TestDb<UpsertSchema>) {
                let UpsertSchema {
                    rows,
                    named_row_idx,
                    ..
                } = schema;
                db.insert(rows)
                    .value(InsertRow::new().with_id(1).with_name("taken"))
                    .execute();
                let statement = db
                    .insert(rows)
                    .value(InsertRow::new().with_id(2).with_name("taken"))
                    .on_conflict(named_row_idx)
                    .do_nothing();
                assert_eq!(
                    sql_shape(&statement.to_sql().sql()),
                    "INSERTINTOupsert_rows(id,name)VALUES(?,?)\
                     ONCONFLICT(name)WHEREname<>''DONOTHING"
                );
                let changed = statement.execute();
                assert_eq!(changed.affected_rows(), 0);

                // A predicate of the statement's own replaces it. Not run: a
                // bound value cannot imply the index's predicate.
                let explicit = db
                    .insert(rows)
                    .value(InsertRow::new().with_id(3).with_name("taken"))
                    .on_conflict(named_row_idx)
                    .r#where(neq(rows.name, ""))
                    .do_nothing();
                assert_eq!(
                    sql_shape(&explicit.to_sql().sql()),
                    "INSERTINTOupsert_rows(id,name)VALUES(?,?)\
                     ONCONFLICT(name)WHEREupsert_rows.name<>?DONOTHING"
                );
            }

            /// `DEFAULT VALUES` inserts one row, so it cannot stand for several.
            #[drizzle::test($dialect)]
            fn rows_of_defaults_are_all_inserted(db: &mut TestDb<UpsertSchema>) {
                let UpsertSchema { defaults, .. } = schema;
                let returned: Vec<i32> = db
                    .insert(defaults)
                    .values([
                        InsertDefaultRow::new(),
                        InsertDefaultRow::new(),
                        InsertDefaultRow::new(),
                    ])
                    .returning(defaults.number)
                    .all();
                assert_eq!(returned, [5, 5, 5]);
                db.insert(defaults).value(InsertDefaultRow::new()).execute();
                // An upsert clause cannot follow `DEFAULT VALUES`.
                db.insert(defaults)
                    .value(InsertDefaultRow::new())
                    .on_conflict_do_nothing()
                    .execute();
                let labels: Vec<String> = db.select(defaults.label).from(defaults).all();
                assert_eq!(labels, ["x"; 5]);
            }

            #[drizzle::test($dialect)]
            fn returning_gives_the_changed_rows_or_their_number(db: &mut TestDb<UpsertSchema>) {
                let UpsertSchema { rows, .. } = schema;
                let row = |id, name: &'static str| InsertRow::new().with_id(id).with_name(name);

                let insert = db.insert(rows).values([row(1, "a")]).returning(());
                assert_eq!(
                    sql_shape(&insert.to_sql().sql()),
                    "INSERTINTOupsert_rows(id,name)VALUES(?,?)RETURNINGupsert_rows.id,upsert_rows.name"
                );
                let inserted: Vec<SelectRow> = insert.all();
                assert_eq!(inserted.len(), 1);
                assert_eq!((inserted[0].id, inserted[0].name.as_str()), (1, "a"));

                let update = db
                    .update(rows)
                    .set(UpdateRow::default().with_name("b"))
                    .r#where(eq(rows.id, 1))
                    .returning(());
                assert_eq!(
                    sql_shape(&update.to_sql().sql()),
                    "UPDATEupsert_rowsSETname=?WHEREupsert_rows.id=?\
                     RETURNINGupsert_rows.id,upsert_rows.name"
                );
                let updated: Vec<SelectRow> = update.all();
                assert_eq!(updated.len(), 1);
                assert_eq!((updated[0].id, updated[0].name.as_str()), (1, "b"));

                // A row struct chooses the columns.
                let inserted: Option<ReturnedName> = db
                    .insert(rows)
                    .value(row(9, "x"))
                    .returning(ReturnedName::Select)
                    .get();
                assert_eq!(inserted.expect("a row").name, "x");
                let updated: Option<ReturnedName> = db
                    .update(rows)
                    .set(UpdateRow::default().with_name("y"))
                    .r#where(eq(rows.id, 9))
                    .returning(ReturnedName::Select)
                    .get();
                assert_eq!(updated.expect("a row").name, "y");
                let deleted: Option<ReturnedName> = db
                    .delete(rows)
                    .r#where(eq(rows.id, 9))
                    .returning(ReturnedName::Select)
                    .get();
                assert_eq!(deleted.expect("a row").name, "y");

                // `execute` counts the rows instead of failing on them.
                let inserted = db
                    .insert(rows)
                    .values([row(2, "c"), row(3, "d")])
                    .returning(rows.id)
                    .execute();
                assert_eq!(inserted.affected_rows(), 2);
                let updated = db
                    .update(rows)
                    .set(UpdateRow::default().with_name("e"))
                    .r#where(eq(rows.id, 3))
                    .returning(rows.id)
                    .execute();
                assert_eq!(updated.affected_rows(), 1);
                let deleted = db
                    .delete(rows)
                    .r#where(gt(rows.id, 1))
                    .returning(rows.id)
                    .execute();
                assert_eq!(deleted.affected_rows(), 2);
                let names: Vec<String> = db.select(rows.name).from(rows).all();
                assert_eq!(names, ["b"]);
            }
        }
    };
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) use shared_upsert_suite;
pub(crate) use shared_write_suite;
