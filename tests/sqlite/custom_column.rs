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

crate::common::custom_columns::shared_custom_column_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteFromRow,
    "BLOB"
);

#[SQLiteTable(NAME = "custom_explicit_blob")]
struct ExplicitBlob {
    #[column(PRIMARY)]
    id: i32,
    #[column(blob)]
    payload: Option<U32Be>,
}

#[derive(SQLiteSchema)]
struct ExplicitBlobSchema {
    rows: ExplicitBlob,
}

#[drizzle::test]
fn an_explicit_blob_column_uses_the_same_codec(db: &mut TestDb<ExplicitBlobSchema>) {
    let ExplicitBlobSchema { rows } = schema;
    let value = U32Be(0x0102_0304);
    db.insert(rows)
        .value(InsertExplicitBlob::new().with_payload(value))
        .execute();
    db.insert(rows)
        .value(InsertExplicitBlob::new().with_payload(SQLiteInsertValue::Null))
        .execute();

    let classes: Vec<String> = db
        .select(r#typeof(rows.payload))
        .from(rows)
        .order_by(rows.id)
        .all();
    assert_eq!(classes, ["blob", "null"]);
    let models: Vec<SelectExplicitBlob> = db.select(()).from(rows).order_by(rows.id).all();
    let payloads: Vec<_> = models.iter().map(|row| row.payload).collect();
    assert_eq!(payloads, [Some(value), None]);
    #[cfg(feature = "query")]
    {
        let row = db.query(rows).find_first().expect("a row");
        assert_eq!(row.payload, Some(value));
    }
}
