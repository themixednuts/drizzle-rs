#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::core::expr::*;
use drizzle::error::DrizzleError;
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::traits::DrizzleSQLiteColumn;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
struct U32Be(u32);

impl DrizzleSQLiteColumn for U32Be {
    type SQLType = drizzle::sqlite::types::Blob;

    const SQL_TYPE: &'static str = "BLOB";

    fn decode(value: SQLiteValueRef<'_>) -> Result<Self, DrizzleError> {
        let SQLiteValueRef::Blob(value) = value else {
            return Err(DrizzleError::ConversionError(
                "U32Be must be stored as BLOB".into(),
            ));
        };

        let bytes: [u8; 4] = value.try_into().map_err(|_| {
            DrizzleError::ConversionError(
                format!("expected 4 bytes for U32Be, got {}", value.len()).into(),
            )
        })?;
        Ok(Self(u32::from_be_bytes(bytes)))
    }

    fn encode(&self) -> SQLiteValue<'_> {
        SQLiteValue::Blob(Cow::Owned(self.0.to_be_bytes().to_vec()))
    }

    fn encode_owned(self) -> SQLiteValue<'static> {
        SQLiteValue::from(self.0.to_be_bytes().to_vec())
    }
}

impl<Row: drizzle::sqlite::traits::DrizzleRowByIndex> drizzle::core::FromDrizzleRow<Row> for U32Be {
    const COLUMN_COUNT: usize = 1;

    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        row.get_column(offset)
    }
}

impl<Row> drizzle::core::RowColumnList<Row> for U32Be {
    type Columns = drizzle::core::Cons<Self, drizzle::core::Nil>;
}

#[test]
fn custom_sqlite_column_decode_rejects_invalid_storage() {
    assert!(U32Be::decode(SQLiteValueRef::Text("1")).is_err());
    assert!(U32Be::decode(SQLiteValueRef::Blob(&[1, 2, 3])).is_err());
}

#[cfg(feature = "query")]
#[test]
fn projected_blob_decode_rejects_corrupt_and_mismatched_storage() {
    let malformed = drizzle::core::serde_json::json!({
        "$drizzle_storage": "blob",
        "$drizzle_value": "A",
    });
    let non_ascii = drizzle::core::serde_json::json!({
        "$drizzle_storage": "blob",
        "$drizzle_value": "é",
    });
    let text_in_blob_affinity = drizzle::core::serde_json::json!({
        "$drizzle_storage": "text",
        "$drizzle_value": "AB",
    });

    assert!(U32Be::decode_json(&malformed).is_err());
    assert!(U32Be::decode_json(&non_ascii).is_err());
    assert!(U32Be::decode_json(&text_in_blob_affinity).is_err());
}

#[test]
fn custom_sqlite_column_converts_from_borrowed_value_ref() {
    let bytes = [0x01, 0x02, 0x03, 0x04];
    let value = SQLiteValue::Blob(Cow::Borrowed(&bytes));

    assert_eq!(value.convert::<U32Be>().unwrap(), U32Be(0x0102_0304));
}

#[SQLiteTable(NAME = "custom_u32_be_test")]
struct CustomU32BeTest {
    #[column(PRIMARY)]
    id: i32,
    payload: U32Be,
    #[column(blob)]
    explicit_payload: Option<U32Be>,
    optional_payload: Option<U32Be>,
}

#[derive(SQLiteSchema)]
struct CustomU32BeSchema {
    custom_u32_be_test: CustomU32BeTest,
}

tag!(CustomU32BeAlias, "custom_u32_alias");

#[drizzle::test]
fn custom_sqlite_column_roundtrip_and_metadata(db: &mut TestDb<CustomU32BeSchema>) {
    let table = schema.custom_u32_be_test;

    assert!(CustomU32BeTest::ddl_sql().contains("`payload` BLOB NOT NULL"));
    assert_eq!(
        <CustomU32BeTest as drizzle::core::DrizzleTable>::TABLE_REF.columns[1].sql_type,
        "BLOB"
    );

    let value = U32Be(0x0102_0304);
    let row = InsertCustomU32BeTest::new(value).with_optional_payload(SQLiteInsertValue::Null);
    db.insert(table).values([row]).execute();

    let out: Vec<SelectCustomU32BeTest> = db
        .select((
            table.id,
            table.payload,
            table.explicit_payload,
            table.optional_payload,
        ))
        .from(table)
        .r#where(and(
            and(eq(table.payload, value), eq(table.payload, &value)),
            is_null(table.optional_payload),
        ))
        .all();

    assert_eq!(out.len(), 1);
    assert_eq!(out[0].payload, value);
    assert_eq!(out[0].optional_payload, None);

    let optional_matches: Vec<SelectCustomU32BeTest> = db
        .select((
            table.id,
            table.payload,
            table.explicit_payload,
            table.optional_payload,
        ))
        .from(table)
        .r#where(eq(table.optional_payload, value))
        .all();

    assert!(optional_matches.is_empty());

    let alias = CustomU32BeTest::alias::<CustomU32BeAlias>();
    let aliased: Vec<SelectCustomU32BeTest> = db
        .select((
            alias.id,
            alias.payload,
            alias.explicit_payload,
            alias.optional_payload,
        ))
        .from(alias)
        .r#where(eq(alias.payload, value))
        .all();

    assert_eq!(aliased.len(), 1);
    assert_eq!(aliased[0].payload, value);

    #[derive(SQLiteFromRow, Debug)]
    struct Ty(String);
    let ty: Ty = db
        .select(r#typeof(table.payload).alias("payload_type"))
        .from(table)
        .r#where(eq(table.id, 1))
        .get()
        .expect("a row");

    assert_eq!(ty.0, "blob");
}

#[cfg(feature = "query")]
#[drizzle::test]
fn marker_free_blob_query_uses_type_owned_codec(db: &mut TestDb<CustomU32BeSchema>) {
    let table = schema.custom_u32_be_test;
    let value = U32Be(0x0102_0304);
    db.insert(table)
        .values([InsertCustomU32BeTest::new(value).with_explicit_payload(value)])
        .execute();

    let rows = db.query(table).find_many();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].payload, value);
    assert_eq!(rows[0].explicit_payload, Some(value));
}

#[derive(SQLiteFromRow, Debug)]
struct CustomU32BeRow {
    payload: U32Be,
    optional_payload: Option<U32Be>,
}

#[drizzle::test]
fn custom_sqlite_column_decodes_in_from_row(db: &mut TestDb<CustomU32BeSchema>) {
    let table = schema.custom_u32_be_test;

    db.insert(table)
        .values([InsertCustomU32BeTest::new(U32Be(7)).with_optional_payload(U32Be(9))])
        .execute();

    let row: CustomU32BeRow = db
        .select(CustomU32BeRow::Select)
        .from(table)
        .get()
        .expect("a row");
    assert_eq!(row.payload, U32Be(7));
    assert_eq!(row.optional_payload, Some(U32Be(9)));
}

/// A type that is a row of one column can be the whole result or a part of it.
#[drizzle::test]
fn a_custom_column_is_selected_alone_and_in_a_tuple(db: &mut TestDb<CustomU32BeSchema>) {
    let table = schema.custom_u32_be_test;
    db.insert(table)
        .values([InsertCustomU32BeTest::new(U32Be(7))])
        .execute();

    let alone: Vec<U32Be> = db.select(table.payload).from(table).all();
    assert_eq!(alone, [U32Be(7)]);
    let together: Vec<(U32Be, Option<U32Be>)> = db
        .select((table.payload, table.optional_payload))
        .from(table)
        .all();
    assert_eq!(together, [(U32Be(7), None)]);
}
