/// Rows are read by position, so a statement names its columns in the order of
/// the struct. A table has them in another one once a column was added to it
/// with a migration.
macro_rules! shared_column_order_suite {
    ($dialect:ident, $table:ident, $schema:ident $(, returning: $returning:tt)?) => {
        mod shared_column_order {
            use super::*;
            use drizzle_core::tag;

            #[$table(NAME = "ordered_rows")]
            struct OrderedRow {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                first: String,
                second: String,
            }

            #[derive($schema)]
            struct OrderedSchema {
                rows: OrderedRow,
            }

            tag!(RowTag, "r");

            const REORDER: [&str; 2] = [
                "DROP TABLE ordered_rows",
                "CREATE TABLE ordered_rows (second VARCHAR(20) NOT NULL, \
                 first VARCHAR(20) NOT NULL, id INTEGER NOT NULL PRIMARY KEY)",
            ];

            fn row(id: i32) -> (i32, String, String) {
                (id, "first".to_owned(), "second".to_owned())
            }

            fn read(rows: Vec<SelectOrderedRow>) -> Vec<(i32, String, String)> {
                rows.into_iter()
                    .map(|row| (row.id, row.first, row.second))
                    .collect()
            }

            #[drizzle::test($dialect)]
            fn a_select_names_the_columns(db: &mut TestDb<OrderedSchema>) {
                let OrderedSchema { rows } = schema;
                for statement in REORDER {
                    db.execute(SQL::raw(statement));
                }
                db.insert(rows)
                    .value(InsertOrderedRow::new("first", "second").with_id(1))
                    .execute();

                let found: Vec<SelectOrderedRow> = db.select(()).from(rows).all();
                assert_eq!(read(found), [row(1)]);
                let found: Vec<SelectOrderedRow> = db.select(rows).from(rows).all();
                assert_eq!(read(found), [row(1)]);
                let found: Vec<SelectOrderedRow> = db.select_distinct(rows).from(rows).all();
                assert_eq!(read(found), [row(1)]);

                let aliased = OrderedRow::alias::<RowTag>();
                let found: Vec<SelectOrderedRow> = db.select(aliased).from(aliased).all();
                assert_eq!(read(found), [row(1)]);

                let derived = db.select(()).from(rows).alias(RowTag);
                let fields = derived.fields();
                let found: Vec<SelectOrderedRow> = db.select(fields).from(derived).all();
                assert_eq!(read(found), [row(1)]);
            }

            $(crate::common::column_order::returning_order_test!($dialect $returning);)?
        }
    };
}

#[allow(unused_macros)]
macro_rules! returning_order_test {
    ($dialect:ident {}) => {
        use drizzle::core::expr::eq;

        #[drizzle::test($dialect)]
        fn returning_names_the_columns(db: &mut TestDb<OrderedSchema>) {
            let OrderedSchema { rows } = schema;
            for statement in REORDER {
                db.execute(SQL::raw(statement));
            }
            let new = |id| InsertOrderedRow::new("first", "second").with_id(id);
            let change = || UpdateOrderedRow::default().with_first("first");

            let inserted = db.insert(rows).values([new(1), new(2)]).returning(());
            assert!(
                inserted.to_sql().sql().ends_with(
                    r#"RETURNING "ordered_rows"."id", "ordered_rows"."first", "ordered_rows"."second""#
                ),
                "{}",
                inserted.to_sql().sql()
            );
            let found: Vec<SelectOrderedRow> = inserted.all();
                assert_eq!(read(found), [row(1), row(2)]);
            let inserted = db.insert(rows).value(new(3)).returning(rows);
            let found: Vec<SelectOrderedRow> = inserted.all();
                assert_eq!(read(found), [row(3)]);

            // The UPDATE of an upsert does not name another table.
            let upserted = db
                .insert(rows)
                .value(new(1))
                .on_conflict(rows.id)
                .do_update(change())
                .returning(());
            let found: Vec<SelectOrderedRow> = upserted.all();
                assert_eq!(read(found), [row(1)]);

            let updated = db
                .update(rows)
                .set(change())
                .r#where(eq(rows.id, 1))
                .returning(());
            let found: Vec<SelectOrderedRow> = updated.all();
                assert_eq!(read(found), [row(1)]);

            // SQLite knows no alias in RETURNING.
            let aliased = OrderedRow::alias::<RowTag>();
            let update = || db.update(aliased).set(change()).r#where(eq(aliased.id, 1));
            let found: Vec<SelectOrderedRow> = update().returning(()).all();
                assert_eq!(read(found), [row(1)]);
            let found: Vec<SelectOrderedRow> = update().returning(aliased).all();
                assert_eq!(read(found), [row(1)]);
            let found: Vec<(i32, String)> = update().returning((aliased.id, aliased.second)).all();
                assert_eq!(found, [(1, "second".to_owned())]);

            // Nor does a WITH clause.
            let others = db.select(rows.id).from(rows).into_cte(RowTag);
            let deleted = db
                .with(&others)
                .delete(rows)
                .r#where(eq(rows.id, 1))
                .returning(());
            let found: Vec<SelectOrderedRow> = deleted.all();
                assert_eq!(read(found), [row(1)]);
        }
    };
}

#[allow(unused_imports)]
pub(crate) use returning_order_test;
pub(crate) use shared_column_order_suite;
