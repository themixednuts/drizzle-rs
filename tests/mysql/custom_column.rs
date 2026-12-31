#![cfg(any(feature = "mysql-sync", feature = "mysql-async"))]

use drizzle::core::expr::eq;
use drizzle::error::DrizzleError;
use drizzle::mysql::prelude::*;
use drizzle::mysql::traits::DrizzleMySQLColumn;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
struct U32Be(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
struct SignedValue(i64);

#[cfg(feature = "serde")]
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
struct JsonDocument {
    version: u32,
    tags: Vec<String>,
}

impl DrizzleMySQLColumn for U32Be {
    type SQLType = drizzle::mysql::types::Binary;

    const SQL_TYPE: &'static str = "BINARY(4)";

    fn decode(value: MySQLValue<'_>) -> Result<Self, DrizzleError> {
        let MySQLValue::Bytes(value) = value else {
            return Err(DrizzleError::ConversionError(
                "U32Be must be stored as binary data".into(),
            ));
        };
        let bytes: [u8; 4] = value.as_ref().try_into().map_err(|_| {
            DrizzleError::ConversionError(
                format!("expected 4 bytes for U32Be, got {}", value.len()).into(),
            )
        })?;
        Ok(Self(u32::from_be_bytes(bytes)))
    }

    fn encode(&self) -> MySQLValue<'_> {
        MySQLValue::Bytes(Cow::Owned(self.0.to_be_bytes().to_vec()))
    }

    fn encode_owned(self) -> MySQLValue<'static> {
        MySQLValue::from(self.0.to_be_bytes().to_vec())
    }
}

impl<'row, R: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
    drizzle::core::FromDrizzleRow<drizzle::mysql::driver::MySQLRow<'row, R>> for U32Be
{
    const COLUMN_COUNT: usize = 1;

    fn from_row_at(
        row: &drizzle::mysql::driver::MySQLRow<'row, R>,
        offset: usize,
    ) -> Result<Self, DrizzleError> {
        row.decode_column(offset)
    }
}

impl<'row, R: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
    drizzle::core::RowColumnList<drizzle::mysql::driver::MySQLRow<'row, R>> for U32Be
{
    type Columns = drizzle::core::Cons<Self, drizzle::core::Nil>;
}

impl DrizzleMySQLColumn for SignedValue {
    type SQLType = drizzle::mysql::types::BigInt;

    const SQL_TYPE: &'static str = "BIGINT";

    fn decode(value: MySQLValue<'_>) -> Result<Self, DrizzleError> {
        let MySQLValue::Int(value) = value else {
            return Err(DrizzleError::ConversionError(
                "SignedValue must use the signed integer wire representation".into(),
            ));
        };
        Ok(Self(value))
    }

    fn encode(&self) -> MySQLValue<'_> {
        MySQLValue::Int(self.0)
    }
}

#[MySQLTable(NAME = "mysql_custom_u32_be_test")]
struct CustomU32BeTest {
    #[column(PRIMARY)]
    id: i32,
    payload: U32Be,
    signed: SignedValue,
    optional_payload: Option<U32Be>,
}

#[derive(MySQLSchema)]
struct CustomU32BeSchema {
    values: CustomU32BeTest,
    payload_idx: CustomU32BePayloadIdx,
}

#[MySQLIndex]
struct CustomU32BePayloadIdx(CustomU32BeTest::payload);

crate::common::custom_columns::shared_custom_column_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    MySQLFromRow,
    "BINARY(4)"
);

#[test]
fn custom_mysql_column_rejects_invalid_storage() {
    assert!(U32Be::decode(MySQLValue::Int(1)).is_err());
    assert!(U32Be::decode(MySQLValue::from(vec![1, 2, 3])).is_err());
}

#[cfg(feature = "serde")]
#[test]
fn custom_json_uses_the_json_codec() {
    // JSON payloads convert through `Json<T>`, which owns the MySQL JSON
    // codec; the table macro implements nothing on the payload type.
    use drizzle::core::Json;

    fn assert_json<T: DrizzleMySQLColumn<SQLType = drizzle::mysql::types::Json>>() {}

    assert_json::<Json<JsonDocument>>();
    let document = JsonDocument {
        version: 1,
        tags: vec!["typed".to_owned(), "json".to_owned()],
    };
    let wrapped = Json(document.clone());
    let encoded = wrapped.encode();
    assert_eq!(Json::<JsonDocument>::decode(encoded).unwrap().0, document);
}

#[test]
fn custom_mysql_column_owns_encoding_and_metadata() {
    let value = U32Be(0x0102_0304);
    assert_eq!(value.encode().as_bytes(), Some([1, 2, 3, 4].as_slice()));
    assert!(CustomU32BeTest::ddl_sql().contains("`payload` BINARY(4) NOT NULL"));
    assert_eq!(
        <CustomU32BeTest as drizzle::core::DrizzleTable>::TABLE_REF.columns[1].sql_type,
        "BINARY(4)"
    );
    assert!(CustomU32BeTest::ddl_sql().contains("`signed` BIGINT NOT NULL"));
    assert!(CustomU32BePayloadIdx::ddl_sql().contains("(`payload`)"));
}

#[cfg(feature = "query")]
#[test]
fn projected_custom_values_match_wire_variants() {
    use drizzle::core::query::{JsonProjectionKind, QueryTable};

    let binary = drizzle::core::serde_json::json!({
        "$drizzle_storage": "blob",
        "$drizzle_value": "01020304",
    });
    let signed = drizzle::core::serde_json::Value::String((i64::MIN + 7).to_string());

    assert_eq!(
        drizzle::mysql::driver::decode_projected::<U32Be>(&binary).unwrap(),
        U32Be(0x0102_0304)
    );
    assert_eq!(
        drizzle::mysql::driver::decode_projected::<SignedValue>(&signed).unwrap(),
        SignedValue(i64::MIN + 7)
    );
    assert_eq!(
        CustomU32BeTest::JSON_PROJECTIONS
            .iter()
            .find(|projection| projection.column == "payload")
            .unwrap()
            .kind,
        JsonProjectionKind::TaggedHex
    );
    assert_eq!(
        CustomU32BeTest::JSON_PROJECTIONS
            .iter()
            .find(|projection| projection.column == "signed")
            .unwrap()
            .kind,
        JsonProjectionKind::Text
    );
}

#[drizzle::test]
fn a_signed_value_uses_the_integer_wire_format(db: &mut TestDb<CustomU32BeSchema>) {
    let CustomU32BeSchema { values, .. } = schema;
    let signed = SignedValue(i64::MIN + 7);
    db.insert(values)
        .value(InsertCustomU32BeTest::new(1, U32Be(1), signed))
        .execute();
    let selected: SelectCustomU32BeTest = db
        .select(())
        .from(values)
        .r#where(eq(values.signed, signed))
        .get()
        .expect("a row");
    assert_eq!(selected.signed, signed);
    #[cfg(feature = "query")]
    {
        let selected = db.query(values).find_first().expect("a row");
        assert_eq!(selected.signed, signed);
    }
}
