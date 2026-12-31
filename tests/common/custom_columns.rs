/// A column of the caller's own type `U32Be`, through its codec everywhere.
/// `$sql_type` is the SQL type it declares.
macro_rules! shared_custom_column_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident, $sql_type:literal) => {
        mod shared_custom_columns {
            use super::*;
            use drizzle::core::expr::{and, eq, is_null};
            use drizzle_core::tag;

            // The custom column comes first: an `Option` of the model probes
            // it, whatever its wire type, to tell a LEFT JOIN miss from a match.
            #[$table(NAME = "custom_tags")]
            struct Tag {
                payload: U32Be,
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                optional_payload: Option<U32Be>,
            }

            #[$table(NAME = "custom_owners")]
            struct Owner {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = Tag::id)]
                tag_id: Option<i32>,
            }

            #[derive($schema)]
            struct CustomSchema {
                tags: Tag,
                owners: Owner,
            }

            tag!(OtherName, "custom_alias");

            #[test]
            fn the_type_declares_its_sql_type() {
                let ddl = Tag::ddl_sql().replace(['"', '`'], "");
                assert!(
                    ddl.contains(concat!("payload ", $sql_type, " NOT NULL")),
                    "{ddl}"
                );
                assert_eq!(
                    <Tag as DrizzleTable>::TABLE_REF.columns[0].sql_type,
                    $sql_type
                );
            }

            #[drizzle::test($dialect)]
            fn values_go_through_the_codec(db: &mut TestDb<CustomSchema>) {
                let CustomSchema { tags, owners } = schema;
                let (value, optional) = (U32Be(0x0102_0304), U32Be(9));
                db.insert(tags)
                    .value(InsertTag::new(value).with_id(1))
                    .execute();
                db.insert(tags)
                    .value(
                        InsertTag::new(U32Be(7))
                            .with_id(2)
                            .with_optional_payload(optional),
                    )
                    .execute();

                let rows: Vec<SelectTag> = db.select(()).from(tags).order_by(tags.id).all();
                let rows: Vec<_> = rows
                    .iter()
                    .map(|row| (row.payload, row.optional_payload))
                    .collect();
                assert_eq!(rows, [(value, None), (U32Be(7), Some(optional))]);

                let row: Option<SelectTag> = db
                    .select(())
                    .from(tags)
                    .r#where(and(
                        and(eq(tags.payload, value), eq(tags.payload, &value)),
                        is_null(tags.optional_payload),
                    ))
                    .get();
                assert_eq!(row.expect("tag 1").payload, value);

                let changed = U32Be(0x0a0b_0c0d);
                db.update(tags)
                    .set(UpdateTag::default().with_payload(changed))
                    .r#where(eq(tags.optional_payload, optional))
                    .execute();
                let alias = Tag::alias::<OtherName>();
                let ids: Vec<i32> = db
                    .select(alias.id)
                    .from(alias)
                    .r#where(eq(alias.payload, &changed))
                    .all();
                assert_eq!(ids, [2]);

                db.insert(owners)
                    .value(InsertOwner::new().with_id(1).with_tag_id(2))
                    .execute();
                db.insert(owners)
                    .value(InsertOwner::new().with_id(2))
                    .execute();
                let joined: Vec<(SelectOwner, Option<SelectTag>)> = db
                    .select(())
                    .from(owners)
                    .left_join((tags, eq(tags.id, owners.tag_id)))
                    .order_by(owners.id)
                    .all();
                let payloads: Vec<Option<U32Be>> = joined
                    .iter()
                    .map(|(_, tag)| tag.as_ref().map(|tag| tag.payload))
                    .collect();
                assert_eq!(payloads, [Some(changed), None]);
            }

            #[derive($from_row, Debug, PartialEq)]
            struct Payloads {
                payload: U32Be,
                optional_payload: Option<U32Be>,
            }

            /// A type that is a row of one column can be the whole result, a
            /// part of it, or a field of a row struct.
            #[drizzle::test($dialect)]
            fn the_type_is_a_row_of_one_column(db: &mut TestDb<CustomSchema>) {
                let CustomSchema { tags, .. } = schema;
                db.insert(tags)
                    .value(InsertTag::new(U32Be(7)).with_id(1))
                    .execute();

                let alone: Vec<U32Be> = db.select(tags.payload).from(tags).all();
                assert_eq!(alone, [U32Be(7)]);
                let tuple: Vec<(i32, U32Be, Option<U32Be>)> = db
                    .select((tags.id, tags.payload, tags.optional_payload))
                    .from(tags)
                    .all();
                assert_eq!(tuple, [(1, U32Be(7), None)]);
                let fields: Vec<Payloads> = db.select(Payloads::Select).from(tags).all();
                let expected = Payloads {
                    payload: U32Be(7),
                    optional_payload: None,
                };
                assert_eq!(fields, [expected]);
            }

            /// Relational queries read JSON, also through the codec.
            #[cfg(feature = "query")]
            #[drizzle::test($dialect)]
            fn relational_queries_use_the_codec(db: &mut TestDb<CustomSchema>) {
                let CustomSchema { tags, owners } = schema;
                let value = U32Be(0x1020_3040);
                db.insert(tags)
                    .value(
                        InsertTag::new(value)
                            .with_id(1)
                            .with_optional_payload(value),
                    )
                    .execute();
                db.insert(owners)
                    .value(InsertOwner::new().with_id(1).with_tag_id(1))
                    .execute();

                let tag = db.query(tags).find_first().expect("a tag");
                assert_eq!((tag.payload, tag.optional_payload), (value, Some(value)));
                let owner = db.query(owners).with(owners.tag()).find_first();
                let tag = owner.expect("an owner").tag.clone().expect("its tag");
                assert_eq!((tag.payload, tag.optional_payload), (value, Some(value)));
            }
        }
    };
}

pub(crate) use shared_custom_column_suite;
