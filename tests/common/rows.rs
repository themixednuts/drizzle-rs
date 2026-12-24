/// Portable decoded-row cursor contracts.
///
/// Dialect modules supply the schema macros and transaction configuration.
/// The adapter test attribute expands each case for both available driver
/// implementations of that dialect.
macro_rules! shared_rows_suite {
    ($dialect:ident, $table:ident, $schema:ident, $transaction_config:expr) => {
        mod shared_rows {
            use super::*;
            use drizzle::core::expr::{count, eq};

            #[$table(NAME = "shared_rows")]
            struct SharedRow {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[$table(NAME = "shared_row_notes")]
            struct SharedRowNote {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                row_id: i32,
                text: String,
            }

            #[derive($schema)]
            struct SharedRowsSchema {
                rows: SharedRow,
                notes: SharedRowNote,
            }

            #[drizzle::test($dialect)]
            fn typed_builder_rows_decode_in_query_order(db: &mut TestDb<SharedRowsSchema>) {
                let SharedRowsSchema { rows, .. } = schema;
                result!(
                    db.insert(rows)
                        .values([
                            InsertSharedRow::new("first").with_id(1),
                            InsertSharedRow::new("second").with_id(2),
                            InsertSharedRow::new("third").with_id(3),
                        ])
                        .execute()
                )?;

                let mut decoded = result!(db.select(()).from(rows).order_by(asc(rows.id)).rows())?;
                let first = next_row!(decoded)?.expect("first decoded row");
                assert_eq!((first.id, first.name.as_str()), (1, "first"));

                let remaining = collect_rows!(decoded)?;
                assert_eq!(
                    remaining
                        .into_iter()
                        .map(|row| (row.id, row.name))
                        .collect::<Vec<_>>(),
                    [(2, "second".to_owned()), (3, "third".to_owned())]
                );
            }

            #[drizzle::test($dialect)]
            fn direct_rows_release_after_partial_drop(db: &mut TestDb<SharedRowsSchema>) {
                let SharedRowsSchema { rows, .. } = schema;
                result!(
                    db.insert(rows)
                        .values([
                            InsertSharedRow::new("first").with_id(1),
                            InsertSharedRow::new("second").with_id(2),
                            InsertSharedRow::new("third").with_id(3),
                        ])
                        .execute()
                )?;

                let query = SQL::raw("SELECT id, name FROM shared_rows ORDER BY id");
                let mut decoded = result!(db.rows::<_, SelectSharedRow>(query))?;
                assert_eq!(next_row!(decoded)?.expect("first decoded row").id, 1);
                drop(decoded);

                let after_drop: Vec<SelectSharedRow> =
                    result!(db.select(()).from(rows).order_by(asc(rows.id)).all())?;
                assert_eq!(
                    after_drop.into_iter().map(|row| row.id).collect::<Vec<_>>(),
                    [1, 2, 3]
                );
            }

            #[drizzle::test($dialect)]
            fn transaction_rows_and_typed_builders_decode_output(
                db: &mut TestDb<SharedRowsSchema>,
            ) {
                let SharedRowsSchema { rows, .. } = schema;
                result!(
                    db.insert(rows)
                        .values([
                            InsertSharedRow::new("first").with_id(1),
                            InsertSharedRow::new("second").with_id(2),
                        ])
                        .execute()
                )?;

                result!(db.transaction($transaction_config, |tx| {
                    let query = SQL::raw("SELECT id, name FROM shared_rows ORDER BY id");
                    let mut direct = result!(tx.rows::<_, SelectSharedRow>(query))?;
                    assert_eq!(next_row!(direct)?.expect("first transaction row").id, 1);
                    drop(direct);

                    let decoded = result!(tx.select(()).from(rows).order_by(asc(rows.id)).rows())?;
                    let names = collect_rows!(decoded)?
                        .into_iter()
                        .map(|row| row.name)
                        .collect::<Vec<_>>();
                    assert_eq!(names, ["first", "second"]);
                    Ok(())
                }))?;
            }

            #[drizzle::test($dialect)]
            fn rows_decode_column_tuples_and_joined_models(db: &mut TestDb<SharedRowsSchema>) {
                let SharedRowsSchema { rows, notes } = schema;
                result!(
                    db.insert(rows)
                        .values([
                            InsertSharedRow::new("first").with_id(1),
                            InsertSharedRow::new("second").with_id(2),
                        ])
                        .execute()
                )?;
                result!(
                    db.insert(notes)
                        .value(InsertSharedRowNote::new(1, "hello").with_id(10))
                        .execute()
                )?;

                let tuples = result!(
                    db.select((rows.id, rows.name))
                        .from(rows)
                        .order_by(asc(rows.id))
                        .rows()
                )?;
                assert_eq!(
                    collect_rows!(tuples)?,
                    [(1, "first".to_owned()), (2, "second".to_owned())]
                );

                let joined = result!(
                    db.select(())
                        .from(rows)
                        .left_join((notes, eq(notes.row_id, rows.id)))
                        .order_by(asc(rows.id))
                        .rows()
                )?;
                let joined = collect_rows!(joined)?
                    .into_iter()
                    .map(|(row, note)| (row.name, note.map(|note| note.text)))
                    .collect::<Vec<_>>();
                assert_eq!(
                    joined,
                    [
                        ("first".to_owned(), Some("hello".to_owned())),
                        ("second".to_owned(), None)
                    ]
                );

                // A column of the nullable side decodes as an `Option`.
                let columns = result!(
                    db.select((rows.id, notes.text))
                        .from(rows)
                        .left_join((notes, eq(notes.row_id, rows.id)))
                        .order_by(asc(rows.id))
                        .rows()
                )?;
                assert_eq!(
                    collect_rows!(columns)?,
                    [(1, Some("hello".to_owned())), (2, None)]
                );

                result!(db.transaction($transaction_config, |tx| {
                    let tuples = result!(
                        tx.select((rows.id, notes.text))
                            .from(rows)
                            .join((notes, eq(notes.row_id, rows.id)))
                            .rows()
                    )?;
                    assert_eq!(collect_rows!(tuples)?, [(1, "hello".to_owned())]);
                    let columns = result!(
                        tx.select((rows.id, notes.id))
                            .from(notes)
                            .right_join((rows, eq(notes.row_id, rows.id)))
                            .order_by(asc(rows.id))
                            .rows()
                    )?;
                    assert_eq!(collect_rows!(columns)?, [(1, Some(10)), (2, None)]);

                    let joined = result!(
                        tx.select(())
                            .from(rows)
                            .join((notes, eq(notes.row_id, rows.id)))
                            .rows()
                    )?;
                    let joined = collect_rows!(joined)?
                        .into_iter()
                        .map(|(row, note)| (row.name, note.text))
                        .collect::<Vec<_>>();
                    assert_eq!(joined, [("first".to_owned(), "hello".to_owned())]);
                    Ok(())
                }))?;
            }

            #[drizzle::test($dialect)]
            fn an_aggregate_may_stand_next_to_values_that_read_no_column(
                db: &mut TestDb<SharedRowsSchema>,
            ) {
                let SharedRowsSchema { rows, notes } = schema;
                result!(
                    db.insert(rows)
                        .values([
                            InsertSharedRow::new("first").with_id(1),
                            InsertSharedRow::new("second").with_id(2),
                        ])
                        .execute()
                )?;

                // One row: the subquery reads nothing of the outer query.
                let qb = drizzle::$dialect::builder::QueryBuilder::new::<SharedRowsSchema>();
                let note_count = qb.select(count(notes.id)).from(notes);
                let totals: Vec<(i64, Option<i64>)> =
                    result!(db.select((count(rows.id), note_count)).from(rows).all())?;
                assert_eq!(totals, [(2, Some(0))]);
            }
        }
    };
}

pub(crate) use shared_rows_suite;
