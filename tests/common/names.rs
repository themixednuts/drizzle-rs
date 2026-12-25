/// Tables and columns whose names are close to those the macros generate, and
/// a crate path that is only known under another name.
macro_rules! shared_name_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident) => {
        mod shared_names {
            // `T` is the usual name of a type parameter.
            mod renamed {
                use ::drizzle as dz;

                pub mod schema {
                    use super::dz as drizzle;
                    use drizzle::$dialect::prelude::*;

                    #[$table(NAME = "shared_names_t")]
                    pub struct T {
                        #[column(PRIMARY, DEFAULT = 0)]
                        pub id: i32,
                        #[column(references = T::id)]
                        pub self_id: Option<i32>,
                        #[column(UNIQUE)]
                        pub source: i32,
                        pub columns: i32,
                        pub alias: i32,
                        pub ddl_sql: i32,
                        pub a1: i32,
                        pub a_1: i32,
                        pub r#type: i32,
                    }

                    #[derive($schema)]
                    pub struct Schema {
                        pub t: T,
                    }
                }
            }

            use super::*;
            use drizzle::core::expr::{count, eq};
            use renamed::schema::{InsertT, Schema, T, UpdateT};

            #[derive(Debug, PartialEq, $from_row)]
            #[from(T)]
            struct Names {
                a1: i32,
                a_1: i32,
                r#type: i32,
            }

            #[drizzle::test($dialect)]
            fn columns_with_names_of_generated_items(db: &mut TestDb<Schema>) {
                let Schema { t } = schema;
                let row = InsertT::new(10, 2, 3, 4, 5, 6, 7).with_id(1);
                assert!(format!("{row:?}").contains("InsertT"));
                db.insert(t)
                    .values([
                        row.clone().with_self_id(1),
                        InsertT::new(20, 2, 3, 4, 5, 6, 7)
                            .with_id(2)
                            .with_self_id(1),
                    ])
                    .execute();
                db.update(t)
                    .set(UpdateT::default().with_a_1(60).clone())
                    .r#where(eq(t.source, 20))
                    .execute();

                let names: Vec<Names> = db
                    .select(Names::Select)
                    .from(t)
                    .r#where(eq(t.self_id, 1))
                    .order_by(t.id)
                    .all();
                let expected = [6, 60].map(|a_1| Names {
                    a1: 5,
                    a_1,
                    r#type: 7,
                });
                assert_eq!(names, expected);

                let sums: Vec<(i32, i32, i32)> = db
                    .select((t.columns, t.alias, t.ddl_sql))
                    .from(t)
                    .r#where(eq(t.id, 1))
                    .all();
                assert_eq!(sums, [(2, 3, 4)]);
                let rows: Vec<(i64,)> = db.select((count(()),)).from(t).all();
                assert_eq!(rows, [(2,)]);
            }

            #[cfg(feature = "query")]
            #[drizzle::test($dialect)]
            fn relations_of_columns_with_such_names(db: &mut TestDb<Schema>) {
                let Schema { t } = schema;
                db.insert(t)
                    .values([
                        InsertT::new(10, 2, 3, 4, 5, 6, 7)
                            .with_id(1)
                            .with_self_id(1),
                        InsertT::new(20, 2, 3, 4, 5, 6, 7)
                            .with_id(2)
                            .with_self_id(1),
                    ])
                    .execute();
                let rows = db.query(t).with(t.self_()).order_by(asc(t.id)).find_many();
                assert_eq!(rows.len(), 2);
            }
        }
    };
}

pub(crate) use shared_name_suite;
