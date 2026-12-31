/// Row structs: fields by position, by name, or mapped to a column.
macro_rules! shared_from_row_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident) => {
        mod shared_from_row {
            use super::*;
            use drizzle::core::expr::eq;

            #[$table(NAME = "from_row_left")]
            struct Left {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                r#type: String,
            }

            #[$table(NAME = "from_row_right")]
            struct Right {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[derive($schema)]
            struct RowSchema {
                lefts: Left,
                rights: Right,
            }

            #[derive($from_row, Debug, PartialEq)]
            struct Named {
                id: i32,
                name: String,
            }

            #[derive($from_row, Debug, PartialEq)]
            struct Positional(String, i32);

            #[derive($from_row, Debug, PartialEq)]
            #[from(Left)]
            struct Partial {
                name: String,
                r#type: String,
            }

            #[derive($from_row, Debug, PartialEq)]
            #[from(Left)]
            struct Mapped {
                #[column(Left::id)]
                left_id: i32,
                #[column(Left::name)]
                left_name: String,
            }

            /// A `macro_rules!` fragment names a column too.
            macro_rules! row_of {
                ($row:ident, $column:expr) => {
                    #[derive($from_row, Debug, PartialEq)]
                    struct $row {
                        #[column($column)]
                        kind: String,
                    }
                };
            }
            row_of!(FromFragment, Left::r#type);

            fn named(id: i32, name: &str) -> Named {
                Named {
                    id,
                    name: name.to_string(),
                }
            }

            #[drizzle::test($dialect)]
            fn row_structs_name_or_order_their_columns(db: &mut TestDb<RowSchema>) {
                let RowSchema { lefts, .. } = schema;
                db.insert(lefts)
                    .value(InsertLeft::new("left", "kind").with_id(42))
                    .execute();

                let row: Option<Named> = db.select((lefts.id, lefts.name)).from(lefts).get();
                assert_eq!(row, Some(named(42, "left")));
                let row: Option<Positional> = db.select((lefts.name, lefts.id)).from(lefts).get();
                assert_eq!(row, Some(Positional("left".to_string(), 42)));

                let query = db.select(Partial::Select).from(lefts);
                let sql = crate::common::helpers::sql_shape(&query.to_sql().sql());
                assert!(sql.ends_with("typeFROMfrom_row_left"), "{sql}");
                let row: Option<Partial> = query.get();
                assert_eq!(
                    row,
                    Some(Partial {
                        name: "left".to_string(),
                        r#type: "kind".to_string()
                    })
                );
                let row: Option<Mapped> = db.select(Mapped::Select).from(lefts).get();
                assert_eq!(
                    row,
                    Some(Mapped {
                        left_id: 42,
                        left_name: "left".to_string()
                    })
                );
                let row: Option<FromFragment> = db.select(FromFragment::Select).from(lefts).get();
                assert_eq!(
                    row,
                    Some(FromFragment {
                        kind: "kind".to_string()
                    })
                );
            }

            /// Both halves have an `id` and a `name`.
            #[drizzle::test($dialect)]
            fn each_struct_of_a_tuple_reads_its_own_columns(db: &mut TestDb<RowSchema>) {
                let RowSchema { lefts, rights } = schema;
                db.insert(lefts)
                    .value(InsertLeft::new("left", "kind").with_id(1))
                    .execute();
                db.insert(rights)
                    .value(InsertRight::new("right").with_id(2))
                    .execute();
                let row: Option<(Named, Named)> = db
                    .select((lefts.id, lefts.name, rights.id, rights.name))
                    .from(lefts)
                    .inner_join((rights, eq(rights.id, 2)))
                    .get();
                assert_eq!(row, Some((named(1, "left"), named(2, "right"))));
            }
        }
    };
}

pub(crate) use shared_from_row_suite;
