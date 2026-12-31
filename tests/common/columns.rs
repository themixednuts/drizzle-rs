/// What columns store and default to. `$text` is what a text column needs to
/// have a default or a key: a length on MySQL.
macro_rules! shared_column_suite {
    ($dialect:ident, $table:ident, $schema:ident, $update_value:ident, {$($text:tt)*}) => {
        mod shared_columns {
            use super::*;
            use drizzle::core::expr::eq;

            #[$table(NAME = "column_values")]
            struct Values {
                #[column($($text)* PRIMARY)]
                code: String,
                text: String,
                short: i16,
                small: i32,
                large: i64,
                float: f32,
                real: f64,
                flag: bool,
                bytes: Vec<u8>,
                maybe_text: Option<String>,
                maybe_small: Option<i32>,
                maybe_real: Option<f64>,
                maybe_flag: Option<bool>,
                maybe_bytes: Option<Vec<u8>>,
            }

            #[$table(NAME = "column_defaults")]
            struct Defaults {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column($($text)* DEFAULT = "pending")]
                status: String,
                #[column(DEFAULT = 42)]
                answer: i32,
                #[column(DEFAULT = 2.5)]
                ratio: f64,
                #[column(DEFAULT = true)]
                active: bool,
                // The default only fills an omitted value, so the column can
                // still hold NULL and selects as an `Option`.
                #[column(DEFAULT = 7)]
                score: Option<i64>,
                #[column($($text)* DEFAULT = "guest")]
                role: Option<String>,
                #[column(DEFAULT_FN = String::new)]
                empty: String,
                #[column(DEFAULT_FN = || 100)]
                computed: i32,
            }

            #[derive($schema)]
            struct ColumnSchema {
                column_values: Values,
                defaults: Defaults,
            }

            #[drizzle::test($dialect)]
            fn every_plain_type_round_trips(db: &mut TestDb<ColumnSchema>) {
                let table = schema.column_values;
                let text = "こんにちは 🦀 'quotes' \"double\" \n\t\\backslash";
                let bytes: Vec<u8> = (0..=255).collect();
                db.insert(table)
                    .value(
                        InsertValues::new(
                            "all",
                            text,
                            i16::MIN,
                            i32::MIN,
                            i64::MIN,
                            -1.5_f32,
                            f64::MIN,
                            true,
                            bytes.clone(),
                        )
                        .with_maybe_text("optional")
                        .with_maybe_small(789)
                        .with_maybe_real(12.5)
                        .with_maybe_flag(false)
                        .with_maybe_bytes(vec![9, 8, 7]),
                    )
                    .execute();
                db.insert(table)
                    .value(InsertValues::new(
                        "required",
                        "",
                        i16::MAX,
                        i32::MAX,
                        i64::MAX,
                        0.0_f32,
                        45.67,
                        false,
                        vec![],
                    ))
                    .execute();

                let rows: Vec<SelectValues> = db.select(()).from(table).order_by(table.code).all();
                let [all, required] = rows.as_slice() else {
                    panic!("two rows: {rows:?}")
                };
                assert_eq!((all.code.as_str(), all.text.as_str()), ("all", text));
                assert_eq!((all.short, all.small, all.large), (i16::MIN, i32::MIN, i64::MIN));
                assert_eq!((all.float, all.real, all.flag), (-1.5, f64::MIN, true));
                assert_eq!(all.bytes, bytes);
                assert_eq!((required.code.as_str(), required.text.as_str()), ("required", ""));
                assert_eq!(
                    (required.short, required.small, required.large),
                    (i16::MAX, i32::MAX, i64::MAX)
                );
                assert_eq!((required.float, required.real, required.flag), (0.0, 45.67, false));
                assert!(required.bytes.is_empty());
                assert_eq!(all.maybe_text.as_deref(), Some("optional"));
                assert_eq!((all.maybe_small, all.maybe_real), (Some(789), Some(12.5)));
                assert_eq!(all.maybe_flag, Some(false));
                assert_eq!(all.maybe_bytes.as_deref(), Some([9, 8, 7].as_slice()));
                assert_eq!(required.maybe_text, None);
                assert_eq!((required.maybe_small, required.maybe_real), (None, None));
                assert_eq!(required.maybe_flag, None);
                assert_eq!(required.maybe_bytes, None);
            }

            #[drizzle::test($dialect)]
            fn omitted_columns_take_their_defaults(db: &mut TestDb<ColumnSchema>) {
                let table = schema.defaults;
                db.insert(table)
                    .values([InsertDefaults::new().with_id(1), InsertDefaults::new().with_id(2)])
                    .execute();
                db.update(table)
                    .set(
                        UpdateDefaults::default()
                            .with_score($update_value::Null)
                            .with_role($update_value::Null),
                    )
                    .r#where(eq(table.id, 2))
                    .execute();

                let rows: Vec<SelectDefaults> = db.select(()).from(table).order_by(table.id).all();
                assert_eq!(rows.len(), 2);
                for row in &rows {
                    assert_eq!((row.status.as_str(), row.empty.as_str()), ("pending", ""));
                    assert_eq!((row.answer, row.ratio), (42, 2.5));
                    assert_eq!((row.active, row.computed), (true, 100));
                }
                assert_eq!((rows[0].score, rows[0].role.as_deref()), (Some(7), Some("guest")));
                assert_eq!((rows[1].score, rows[1].role.as_deref()), (None, None));
            }

            /// Only what the database fills in is a default in the metadata.
            #[test]
            fn metadata_has_the_defaults_of_the_database() {
                let defaults = <Defaults as DrizzleTable>::TABLE_REF
                    .columns
                    .iter()
                    .filter(|column| column.has_default())
                    .map(|column| column.name)
                    .collect::<Vec<_>>();
                assert_eq!(
                    defaults,
                    ["id", "status", "answer", "ratio", "active", "score", "role"]
                );
            }

            #[cfg(feature = "uuid")]
            #[$table(NAME = "column_uuids")]
            struct Token {
                #[column(PRIMARY, DEFAULT_FN = uuid::Uuid::new_v4)]
                id: uuid::Uuid,
                parent: Option<uuid::Uuid>,
                name: String,
            }

            #[cfg(feature = "uuid")]
            #[derive($schema)]
            struct TokenSchema {
                tokens: Token,
            }

            #[cfg(feature = "uuid")]
            #[drizzle::test($dialect)]
            fn uuids_are_generated_and_match(db: &mut TestDb<TokenSchema>) {
                let TokenSchema { tokens } = schema;
                db.insert(tokens)
                    .values([InsertToken::new("a"), InsertToken::new("b")])
                    .execute();
                let generated: Vec<uuid::Uuid> =
                    db.select(tokens.id).from(tokens).order_by(tokens.name).all();
                assert_eq!(generated.len(), 2);
                assert_ne!(generated[0], generated[1]);
                for id in &generated {
                    assert_eq!(id.get_version(), Some(uuid::Version::Random));
                }

                let own = uuid::Uuid::from_u128(7);
                db.insert(tokens)
                    .value(
                        InsertToken::new("c")
                            .with_id(own)
                            .with_parent(generated[0]),
                    )
                    .execute();
                let row: Option<SelectToken> = db
                    .select(())
                    .from(tokens)
                    .r#where(eq(tokens.parent, generated[0]))
                    .get();
                let row = row.expect("a row");
                assert_eq!((row.id, row.parent), (own, Some(generated[0])));

                db.update(tokens)
                    .set(UpdateToken::default().with_parent(generated[1]))
                    .r#where(eq(tokens.id, own))
                    .execute();
                db.delete(tokens)
                    .r#where(eq(tokens.id, generated[0]))
                    .execute();
                let left: Vec<(String, Option<uuid::Uuid>)> = db
                    .select((tokens.name, tokens.parent))
                    .from(tokens)
                    .order_by(tokens.name)
                    .all();
                assert_eq!(
                    left,
                    [("b".to_string(), None), ("c".to_string(), Some(generated[1]))]
                );
            }
        }
    };
}

pub(crate) use shared_column_suite;
