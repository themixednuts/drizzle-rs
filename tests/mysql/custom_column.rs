#![cfg(any(feature = "mysql-sync", feature = "mysql-async"))]

use drizzle::core::expr::{and, eq};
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

tag!(CustomU32BeAlias, "mysql_custom_u32_alias");

#[cfg(feature = "serde")]
#[MySQLTable(NAME = "mysql_custom_json_test")]
struct CustomJsonTest {
    #[column(PRIMARY)]
    id: i32,
    #[column(JSON)]
    document: JsonDocument,
    #[column(JSON)]
    optional_document: Option<JsonDocument>,
}

#[cfg(feature = "serde")]
#[derive(MySQLSchema)]
struct CustomJsonSchema {
    values: CustomJsonTest,
}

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
fn custom_mysql_column_round_trips_through_both_adapters(db: &mut TestDb<CustomU32BeSchema>) {
    let CustomU32BeSchema { values, .. } = schema;
    let value = U32Be(0x0102_0304);
    let signed = SignedValue(i64::MIN + 7);
    db.insert(values)
        .value(InsertCustomU32BeTest::new(1, value, signed).with_optional_payload(value))
        .execute();

    let selected: SelectCustomU32BeTest = db
        .select(())
        .from(values)
        .r#where(and(eq(values.payload, value), eq(values.payload, &value)))
        .get()
        .expect("a row");
    assert_eq!(selected.payload, value);
    assert_eq!(selected.signed, signed);
    assert_eq!(selected.optional_payload, Some(value));

    let replacement = U32Be(0x0a0b_0c0d);
    db.update(values)
        .set(UpdateCustomU32BeTest::default().with_payload(replacement))
        .r#where(eq(values.id, 1))
        .execute();

    let alias = CustomU32BeTest::alias::<CustomU32BeAlias>();
    let selected: SelectCustomU32BeTest = db
        .select(())
        .from(alias)
        .r#where(eq(alias.payload, &replacement))
        .get()
        .expect("a row");
    assert_eq!(selected.payload, replacement);
}

#[cfg(feature = "serde")]
#[drizzle::test]
fn custom_json_round_trips_through_both_adapters(db: &mut TestDb<CustomJsonSchema>) {
    let document = JsonDocument {
        version: 1,
        tags: vec!["typed".to_owned(), "json".to_owned()],
    };
    let optional_document = JsonDocument {
        version: 2,
        tags: vec!["optional".to_owned()],
    };
    let values = schema.values;
    db.insert(values)
        .value(
            InsertCustomJsonTest::new(1, document.clone())
                .with_optional_document(optional_document.clone()),
        )
        .execute();

    let selected: SelectCustomJsonTest = db.select(()).from(values).get().expect("a row");
    assert_eq!(selected.document, document);
    assert_eq!(selected.optional_document, Some(optional_document.clone()));

    #[cfg(feature = "query")]
    {
        let selected = db.query(values).find_first().unwrap();
        assert_eq!(selected.document, document);
        assert_eq!(selected.optional_document, Some(optional_document));
    }
}

#[cfg(feature = "query")]
#[drizzle::test(mysql)]
fn custom_mysql_column_uses_its_codec_in_relational_queries(db: &mut TestDb<CustomU32BeSchema>) {
    let CustomU32BeSchema { values, .. } = schema;
    let value = U32Be(0x1020_3040);
    let signed = SignedValue(i64::MIN + 9);
    db.insert(values)
        .value(InsertCustomU32BeTest::new(1, value, signed))
        .execute();

    let selected = db.query(values).find_first().unwrap();
    assert_eq!(selected.payload, value);
    assert_eq!(selected.signed, signed);
    assert_eq!(selected.optional_payload, None);
}

#[cfg(feature = "serde")]
fn new_document() -> JsonDocument {
    JsonDocument {
        version: 1,
        tags: Vec::new(),
    }
}

#[cfg(feature = "serde")]
#[MySQLTable(NAME = "mysql_json_defaults")]
struct JsonDefault {
    #[column(PRIMARY)]
    id: i32,
    #[column(JSON, DEFAULT_FN = new_document)]
    document: JsonDocument,
    #[column(JSON, DEFAULT_FN = || Some(new_document()))]
    backup: Option<JsonDocument>,
    #[column(JSON, DEFAULT_FN = || None)]
    missing: Option<JsonDocument>,
}

#[cfg(feature = "serde")]
#[derive(MySQLSchema)]
struct JsonDefaultSchema {
    values: JsonDefault,
}

/// `DEFAULT_FN` on a JSON column returns the declared type, as elsewhere.
#[cfg(feature = "serde")]
#[drizzle::test]
fn json_columns_take_application_defaults(db: &mut TestDb<JsonDefaultSchema>) {
    let JsonDefaultSchema { values } = schema;
    db.insert(values).value(InsertJsonDefault::new(1)).execute();

    let row: SelectJsonDefault = db.select(()).from(values).get().expect("a row");
    assert_eq!(row.document, new_document());
    assert_eq!(row.backup, Some(new_document()));
    assert_eq!(row.missing, None);
}

/// A type that is a row of one column can be the whole result, a part of it,
/// or a field of a row struct.
#[drizzle::test]
fn a_custom_column_is_selected_by_itself(db: &mut TestDb<CustomU32BeSchema>) {
    #[derive(Debug, PartialEq, MySQLFromRow)]
    #[from(CustomU32BeTest)]
    struct Payloads {
        payload: U32Be,
        optional_payload: Option<U32Be>,
    }

    let CustomU32BeSchema { values, .. } = schema;
    db.insert(values)
        .value(InsertCustomU32BeTest::new(1, U32Be(7), SignedValue(2)))
        .execute();

    let alone: Vec<U32Be> = db.select(values.payload).from(values).all();
    assert_eq!(alone, [U32Be(7)]);
    let together: Vec<(i32, U32Be, Option<U32Be>)> = db
        .select((values.id, values.payload, values.optional_payload))
        .from(values)
        .all();
    assert_eq!(together, [(1, U32Be(7), None)]);
    let fields: Vec<Payloads> = db.select(Payloads::Select).from(values).all();
    let expected = Payloads {
        payload: U32Be(7),
        optional_payload: None,
    };
    assert_eq!(fields, [expected]);
}
