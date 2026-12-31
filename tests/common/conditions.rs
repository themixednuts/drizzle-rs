/// Portable condition and grouping behavior.
macro_rules! shared_condition_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident) => {
        mod shared_conditions {
            use super::*;
            use drizzle::core::{
                asc,
                expr::{
                    alias, and, between, count, eq, gt, gte, in_array, is_not_null, is_null, like,
                    lt, lte, neq, not, not_between, not_in_array, not_like, or,
                },
            };

            #[$table(NAME = "shared_condition_rows")]
            struct SharedConditionRow {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                active: bool,
                age: Option<i32>,
            }

            #[derive($schema)]
            struct SharedConditionSchema {
                rows: SharedConditionRow,
            }

            #[derive(Debug, $from_row)]
            struct SharedConditionCount {
                active: bool,
                total: i64,
            }

            #[drizzle::test($dialect)]
            fn comparisons_and_logical_conditions(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("Alice", true)
                            .with_id(1)
                            .with_age(20),
                        InsertSharedConditionRow::new("Bob", false)
                            .with_id(2)
                            .with_age(30),
                        InsertSharedConditionRow::new("Charlie", true)
                            .with_id(3)
                            .with_age(40),
                    ])
                    .execute();

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(and(gt(rows.id, 1), eq(rows.active, true)))
                    .all();
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].name, "Charlie");

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(or(eq(rows.name, "Alice"), eq(rows.name, "Bob")))
                    .order_by(asc(rows.id))
                    .all();
                assert_eq!(
                    selected
                        .iter()
                        .map(|row| row.name.as_str())
                        .collect::<Vec<_>>(),
                    ["Alice", "Bob"]
                );

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(not(eq(rows.active, true)))
                    .all();
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].name, "Bob");
            }

            #[drizzle::test($dialect)]
            fn set_range_null_and_pattern_conditions(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("Alpha", true)
                            .with_id(1)
                            .with_age(20),
                        InsertSharedConditionRow::new("Alpine", true)
                            .with_id(3)
                            .with_age(40),
                    ])
                    .execute();
                db.insert(rows)
                    .value(InsertSharedConditionRow::new("Beta", false).with_id(2))
                    .execute();

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(in_array(rows.id, [1, 3]))
                    .all();
                assert_eq!(selected.len(), 2);

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(not_in_array(rows.id, [1, 3]))
                    .all();
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].name, "Beta");

                let empty_in = db
                    .select(())
                    .from(rows)
                    .r#where(in_array(rows.id, Vec::<i32>::new()));
                assert!(empty_in.to_sql().sql().ends_with(" WHERE FALSE"));
                let selected: Vec<SelectSharedConditionRow> = empty_in.all();
                assert!(selected.is_empty());

                let empty_not_in = db
                    .select(())
                    .from(rows)
                    .r#where(not_in_array(rows.id, Vec::<i32>::new()));
                assert!(empty_not_in.to_sql().sql().ends_with(" WHERE TRUE"));
                let selected: Vec<SelectSharedConditionRow> = empty_not_in.all();
                assert_eq!(selected.len(), 3);

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(between(rows.age, 20, 30))
                    .all();
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].name, "Alpha");

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(not_between(rows.age, 20, 30))
                    .all();
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].name, "Alpine");

                let null_rows: Vec<SelectSharedConditionRow> =
                    db.select(()).from(rows).r#where(is_null(rows.age)).all();
                assert_eq!(null_rows.len(), 1);
                assert_eq!(null_rows[0].name, "Beta");

                let non_null_rows: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(is_not_null(rows.age))
                    .all();
                assert_eq!(non_null_rows.len(), 2);

                let selected: Vec<SelectSharedConditionRow> = db
                    .select(())
                    .from(rows)
                    .r#where(like(rows.name, "Al%"))
                    .all();
                assert_eq!(selected.len(), 2);
            }

            #[drizzle::test($dialect)]
            fn values_compare(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("Apple Pie", true)
                            .with_id(1)
                            .with_age(20),
                        InsertSharedConditionRow::new("Apple \"Juice\"", false)
                            .with_id(2)
                            .with_age(30),
                        InsertSharedConditionRow::new("Orange Juice", true)
                            .with_id(3)
                            .with_age(40),
                    ])
                    .execute();

                macro_rules! ids {
                    ($condition:expr) => {{
                        let ids: Vec<i32> = result!(
                            db.select(rows.id)
                                .from(rows)
                                .r#where($condition)
                                .order_by(rows.id)
                                .all()
                        )?;
                        ids
                    }};
                }
                assert_eq!(ids!(eq(rows.name, "Apple Pie")), [1]);
                assert_eq!(ids!(neq(rows.name, "Apple Pie")), [2, 3]);
                assert_eq!(ids!(neq(rows.name, "")), [1, 2, 3]);
                assert_eq!(ids!(gt(rows.age, 30)), [3]);
                assert_eq!(ids!(gte(rows.age, 30)), [2, 3]);
                assert_eq!(ids!(lt(rows.age, 30)), [1]);
                assert_eq!(ids!(lte(rows.age, 30)), [1, 2]);
                assert_eq!(
                    ids!(in_array(rows.name, ["Apple Pie", "Orange Juice"])),
                    [1, 3]
                );
                assert_eq!(ids!(not_in_array(rows.name, ["Apple Pie"])), [2, 3]);
                assert_eq!(ids!(like(rows.name, "%\"Juice\"")), [2]);
                assert_eq!(ids!(like(rows.name, "%Juice%")), [2, 3]);
                assert_eq!(ids!(not_like(rows.name, "Apple%")), [3]);
                assert_eq!(
                    ids!(and(
                        or(eq(rows.name, "Apple Pie"), gt(rows.age, 25)),
                        eq(rows.active, true)
                    )),
                    [1, 3]
                );
            }

            /// `where(None)` and `and(x, None)` do not render a NULL condition.
            #[drizzle::test($dialect)]
            fn a_missing_condition_filters_nothing(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("Apple", true).with_id(1),
                        InsertSharedConditionRow::new("Banana", true).with_id(2),
                    ])
                    .execute();

                let name: Option<&str> = None;
                let by_name = || name.map(|name| eq(rows.name, name));
                let query = db.select(rows.id).from(rows).r#where(by_name());
                assert!(
                    query.to_sql().sql().ends_with(" WHERE TRUE"),
                    "{}",
                    query.to_sql().sql()
                );
                let ids: Vec<i32> = query.all();
                assert_eq!(ids.len(), 2);
                let ids: Vec<i32> = db
                    .select(rows.id)
                    .from(rows)
                    .r#where(and(gt(rows.id, 1), by_name()))
                    .all();
                assert_eq!(ids, [2]);
                let ids: Vec<i32> = db
                    .select(rows.id)
                    .from(rows)
                    .r#where(or(by_name(), eq(rows.id, 1)))
                    .all();
                assert_eq!(ids, [1]);
            }

            /// `NOT x IS NULL` means `NOT (x IS NULL)`, so a condition used as an
            /// operand needs its own parentheses.
            #[drizzle::test($dialect)]
            fn a_condition_can_be_an_operand(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("a", true).with_id(1),
                        InsertSharedConditionRow::new("b", false).with_id(2),
                    ])
                    .execute();
                db.insert(rows)
                    .value(
                        InsertSharedConditionRow::new("c", true)
                            .with_id(3)
                            .with_age(9),
                    )
                    .execute();

                macro_rules! ids {
                    ($condition:expr) => {{
                        let ids: Vec<i32> = result!(
                            db.select(rows.id)
                                .from(rows)
                                .r#where($condition)
                                .order_by(rows.id)
                                .all()
                        )?;
                        ids
                    }};
                }
                assert!(ids!(is_null(not(rows.active))).is_empty());
                assert!(ids!(is_null(not(is_null(rows.age)))).is_empty());
                assert_eq!(ids!(eq(rows.active, is_null(rows.age))), [1]);
                assert_eq!(ids!(eq(is_null(rows.age), eq(rows.active, false))), [2, 3]);
                assert_eq!(ids!(in_array(not(rows.active), [true])), [2]);

                db.delete(rows).r#where(is_null(not(rows.active))).execute();
                let left: i64 = db.select(count(rows.id)).from(rows).get();
                assert_eq!(left, 3);
            }

            #[drizzle::test($dialect)]
            fn grouping_and_having(db: &mut TestDb<SharedConditionSchema>) {
                let SharedConditionSchema { rows } = schema;
                db.insert(rows)
                    .values([
                        InsertSharedConditionRow::new("Alice", true).with_id(1),
                        InsertSharedConditionRow::new("Bob", true).with_id(2),
                        InsertSharedConditionRow::new("Charlie", false).with_id(3),
                    ])
                    .execute();

                let grouped: Vec<SharedConditionCount> = db
                    .select((rows.active, alias(count(rows.id), "total")))
                    .from(rows)
                    .group_by(rows.active)
                    .having(gt(count(rows.id), 1_i64))
                    .all();

                assert_eq!(grouped.len(), 1);
                assert!(grouped[0].active);
                assert_eq!(grouped[0].total, 2);
            }
        }
    };
}

pub(crate) use shared_condition_suite;
