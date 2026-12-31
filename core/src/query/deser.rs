//! Deserialization from JSON columns in query results.

use core::fmt;
use core::marker::PhantomData;
use core::str::FromStr;

use serde::Deserialize;
use serde::de::{self, DeserializeOwned, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::error::DrizzleError;
use crate::prelude::*;
use crate::relation::RelationDef;

use super::row::QueryRow;
use super::store::RelEntry;

/// Decodes one field from a JSON object map.
///
/// Generated table models implement this so relation rows can be decoded in a
/// single serde pass without building an intermediate JSON tree.
pub trait JsonObjectDecoder<'de>: Sized {
    /// Scratch state used while a JSON object is being read.
    type State;

    /// Creates an empty decode state.
    fn begin() -> Self::State;

    /// Attempts to decode `key` from `map` into `state`.
    ///
    /// Returns `true` when the key was consumed. If this returns `false`, the
    /// caller remains responsible for consuming the map value.
    ///
    /// # Errors
    /// Returns the serde map error when a matched field fails to decode.
    fn decode_field<A>(state: &mut Self::State, key: &str, map: &mut A) -> Result<bool, A::Error>
    where
        A: MapAccess<'de>;

    /// Builds the decoded value from its completed state.
    ///
    /// # Errors
    /// Returns a serde error when required fields were not present.
    fn finish<E>(state: Self::State) -> Result<Self, E>
    where
        E: de::Error;
}

/// Deserializes a value directly from JSON text.
pub trait FromJsonObject: Sized {
    /// Reads `Self` from a JSON string.
    ///
    /// # Errors
    /// Returns `DrizzleError` if the JSON text cannot be decoded as `Self`.
    fn from_json_str(json: &str, context: &str) -> Result<Self, DrizzleError>;
}

impl<T> FromJsonObject for T
where
    T: for<'de> Deserialize<'de>,
{
    #[inline]
    fn from_json_str(json: &str, context: &str) -> Result<Self, DrizzleError> {
        serde_json::from_str(json)
            .map_err(|e| DrizzleError::Other(format!("failed to parse {context} JSON: {e}").into()))
    }
}

/// Deserializes a `RelEntry` chain from relation JSON columns.
pub trait DeserializeStore: Sized {
    /// Reads relation JSON columns from a positional row reader.
    ///
    /// Each relation column is parsed when its matching relation field is
    /// decoded.
    ///
    /// # Errors
    /// Returns `DrizzleError` if a JSON column is missing or fails to decode.
    fn from_json_columns<'r, F>(next: &mut F) -> Result<Self, DrizzleError>
    where
        F: FnMut() -> Result<Option<Cow<'r, str>>, DrizzleError>;
}

impl DeserializeStore for () {
    #[inline]
    fn from_json_columns<'r, F>(_next: &mut F) -> Result<Self, DrizzleError>
    where
        F: FnMut() -> Result<Option<Cow<'r, str>>, DrizzleError>,
    {
        Ok(())
    }
}

impl<'de> JsonObjectDecoder<'de> for () {
    type State = ();

    #[inline]
    fn begin() -> Self::State {}

    #[inline]
    fn decode_field<A>(_state: &mut Self::State, _key: &str, _map: &mut A) -> Result<bool, A::Error>
    where
        A: MapAccess<'de>,
    {
        Ok(false)
    }

    #[inline]
    fn finish<E>(_state: Self::State) -> Result<Self, E>
    where
        E: de::Error,
    {
        Ok(())
    }
}

impl<Rel, Data, Rest> DeserializeStore for RelEntry<Rel, Data, Rest>
where
    Rel: RelationDef,
    Data: FromJsonColumn,
    Rest: DeserializeStore,
{
    fn from_json_columns<'r, F>(next: &mut F) -> Result<Self, DrizzleError>
    where
        F: FnMut() -> Result<Option<Cow<'r, str>>, DrizzleError>,
    {
        let json = next()?;
        let data = Data::from_json_column(json.as_deref(), Rel::NAME)
            .map_err(|e| DrizzleError::Other(format!("relation '{}': {e}", Rel::NAME).into()))?;
        let rest = Rest::from_json_columns(next)?;
        Ok(Self::new(data, rest))
    }
}

impl<'de, Rel, Data, Rest> JsonObjectDecoder<'de> for RelEntry<Rel, Data, Rest>
where
    Rel: RelationDef,
    Data: FromJsonField<'de>,
    Rest: JsonObjectDecoder<'de>,
{
    type State = (Option<Data>, Rest::State);

    fn begin() -> Self::State {
        (None, Rest::begin())
    }

    fn decode_field<A>(state: &mut Self::State, key: &str, map: &mut A) -> Result<bool, A::Error>
    where
        A: MapAccess<'de>,
    {
        if key == Rel::NAME {
            state.0 = Some(Data::decode_json_field(map, Rel::NAME)?);
            return Ok(true);
        }

        Rest::decode_field(&mut state.1, key, map)
    }

    fn finish<E>(state: Self::State) -> Result<Self, E>
    where
        E: de::Error,
    {
        let data = match state.0 {
            Some(data) => data,
            None => Data::missing_json_field(Rel::NAME)?,
        };
        let rest = Rest::finish(state.1)?;
        Ok(Self::new(data, rest))
    }
}

/// Parses a relation's wrapped data from JSON text.
///
/// Implemented for `Vec<T>` (Many), `Option<T>` (`OptionalOne`), and
/// `QueryRow<Base, Store>` (One).
pub trait FromJsonColumn: Sized {
    /// Converts an optional JSON column into this relation data type.
    ///
    /// # Errors
    /// Returns `DrizzleError` when the JSON text does not match the expected
    /// shape for this type.
    fn from_json_column(json: Option<&str>, context: &str) -> Result<Self, DrizzleError>;
}

/// Decodes a relation field from a parent JSON object.
pub trait FromJsonField<'de>: Sized {
    /// Reads this value from a serde map entry.
    ///
    /// # Errors
    /// Returns the serde map error if the value fails to decode.
    fn decode_json_field<A>(map: &mut A, context: &str) -> Result<Self, A::Error>
    where
        A: MapAccess<'de>;

    /// Supplies the value for a missing relation field.
    ///
    /// # Errors
    /// Returns a serde error when the relation is required.
    fn missing_json_field<E>(context: &str) -> Result<Self, E>
    where
        E: de::Error;
}

impl<T> FromJsonColumn for Vec<T>
where
    T: for<'de> Deserialize<'de>,
{
    fn from_json_column(json: Option<&str>, context: &str) -> Result<Self, DrizzleError> {
        match json {
            Some(json) => serde_json::from_str::<JsonVec<T>>(json)
                .map(|items| items.0)
                .map_err(|e| {
                    DrizzleError::Other(format!("failed to parse {context} JSON: {e}").into())
                }),
            None => Ok(Self::new()),
        }
    }
}

impl<'de, T> FromJsonField<'de> for Vec<T>
where
    T: Deserialize<'de>,
{
    fn decode_json_field<A>(map: &mut A, _context: &str) -> Result<Self, A::Error>
    where
        A: MapAccess<'de>,
    {
        map.next_value::<JsonVec<T>>().map(|items| items.0)
    }

    fn missing_json_field<E>(_context: &str) -> Result<Self, E>
    where
        E: de::Error,
    {
        Ok(Self::new())
    }
}

impl<T> FromJsonColumn for Option<T>
where
    T: for<'de> Deserialize<'de>,
{
    fn from_json_column(json: Option<&str>, context: &str) -> Result<Self, DrizzleError> {
        match json {
            Some(json) => serde_json::from_str(json).map_err(|e| {
                DrizzleError::Other(format!("failed to parse {context} JSON: {e}").into())
            }),
            None => Ok(None),
        }
    }
}

impl<'de, T> FromJsonField<'de> for Option<T>
where
    T: Deserialize<'de>,
{
    fn decode_json_field<A>(map: &mut A, _context: &str) -> Result<Self, A::Error>
    where
        A: MapAccess<'de>,
    {
        map.next_value()
    }

    fn missing_json_field<E>(_context: &str) -> Result<Self, E>
    where
        E: de::Error,
    {
        Ok(None)
    }
}

impl<Base, Store> FromJsonColumn for QueryRow<Base, Store>
where
    Self: for<'de> Deserialize<'de>,
{
    fn from_json_column(json: Option<&str>, context: &str) -> Result<Self, DrizzleError> {
        // A required relation reads SQL NULL when its foreign key refers to a
        // row that does not exist, such as with foreign keys off.
        let missing = || {
            DrizzleError::Other(
                format!(
                    "required relation '{context}' found no row: its foreign key refers to a \
                     row that does not exist"
                )
                .into(),
            )
        };
        let Some(json) = json else {
            return Err(missing());
        };

        let row: Option<Self> = serde_json::from_str(json).map_err(|e| {
            DrizzleError::Other(format!("failed to parse {context} JSON: {e}").into())
        })?;
        row.ok_or_else(missing)
    }
}

impl<'de, Base, Store> FromJsonField<'de> for QueryRow<Base, Store>
where
    Self: Deserialize<'de>,
{
    fn decode_json_field<A>(map: &mut A, context: &str) -> Result<Self, A::Error>
    where
        A: MapAccess<'de>,
    {
        let row: Option<Self> = map.next_value()?;
        row.ok_or_else(|| de::Error::custom(format!("expected non-null relation '{context}'")))
    }

    fn missing_json_field<E>(context: &str) -> Result<Self, E>
    where
        E: de::Error,
    {
        Err(de::Error::custom(format!(
            "missing non-null relation '{context}'"
        )))
    }
}

/// The key of an object, copied only when it has escapes. (serde copies a bare
/// `Cow` every time.)
#[derive(Deserialize)]
struct Key<'a>(#[serde(borrow)] Cow<'a, str>);

impl<'de, Base, Store> Deserialize<'de> for QueryRow<Base, Store>
where
    Base: JsonObjectDecoder<'de>,
    Store: JsonObjectDecoder<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct QueryRowVisitor<Base, Store>(PhantomData<(Base, Store)>);

        impl<'de, Base, Store> Visitor<'de> for QueryRowVisitor<Base, Store>
        where
            Base: JsonObjectDecoder<'de>,
            Store: JsonObjectDecoder<'de>,
        {
            type Value = QueryRow<Base, Store>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a relation row JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut base = Base::begin();
                let mut store = Store::begin();

                while let Some(key) = map.next_key::<Key<'de>>()? {
                    let key = &*key.0;
                    if Base::decode_field(&mut base, key, &mut map)? {
                        continue;
                    }
                    if Store::decode_field(&mut store, key, &mut map)? {
                        continue;
                    }
                    map.next_value::<IgnoredAny>()?;
                }

                Ok(QueryRow::new(Base::finish(base)?, Store::finish(store)?))
            }
        }

        deserializer.deserialize_map(QueryRowVisitor::<Base, Store>(PhantomData))
    }
}

/// Reads a row without relations, for the `Deserialize` impl of a generated
/// select model.
///
/// # Errors
///
/// When the value is not an object, or a column's value does not decode.
#[doc(hidden)]
pub fn deserialize_row<'de, Row, D>(deserializer: D) -> Result<Row, D::Error>
where
    Row: JsonObjectDecoder<'de>,
    D: serde::Deserializer<'de>,
{
    struct RowVisitor<Row>(PhantomData<Row>);

    impl<'de, Row: JsonObjectDecoder<'de>> Visitor<'de> for RowVisitor<Row> {
        type Value = Row;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a row JSON object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Row, A::Error> {
            let mut state = Row::begin();
            while let Some(key) = map.next_key::<Key<'de>>()? {
                if !Row::decode_field(&mut state, &key.0, &mut map)? {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Row::finish(state)
        }
    }

    deserializer.deserialize_map(RowVisitor(PhantomData))
}

/// A field value read from a relational query's JSON projection.
///
/// Generated row decoders read a field into `RawJson` before applying the
/// column's codec, so the generated code never names the JSON library.
pub type RawJson = serde_json::Value;

/// Reads the map's next value as `column`, converted by `decode`.
///
/// # Errors
///
/// The error of the map, or of `decode` with the column's name.
#[doc(hidden)]
pub fn decode_column<'de, T, A: MapAccess<'de>>(
    map: &mut A,
    column: &str,
    decode: fn(RawJson) -> Result<T, DrizzleError>,
) -> Result<T, A::Error> {
    decode(map.next_value()?).map_err(|error| column_error(column, &error))
}

/// Like [`decode_column`], with `None` for `null`.
///
/// # Errors
///
/// The same as [`decode_column`].
#[doc(hidden)]
pub fn decode_nullable_column<'de, T, A: MapAccess<'de>>(
    map: &mut A,
    column: &str,
    decode: fn(RawJson) -> Result<T, DrizzleError>,
) -> Result<Option<T>, A::Error> {
    let raw: RawJson = map.next_value()?;
    if raw.is_null() {
        return Ok(None);
    }
    decode(raw)
        .map(Some)
        .map_err(|error| column_error(column, &error))
}

fn column_error<E: de::Error>(column: &str, error: &DrizzleError) -> E {
    E::custom(format!("field '{column}': {error}"))
}

fn conversion_error(message: impl fmt::Display) -> DrizzleError {
    DrizzleError::ConversionError(message.to_string().into())
}

/// Decodes a boolean, which SQLite and MySQL store as `0` or `1`.
///
/// # Errors
///
/// When the value is neither a boolean nor an integer.
#[doc(hidden)]
pub fn decode_bool(raw: RawJson) -> Result<bool, DrizzleError> {
    raw.as_bool()
        .or_else(|| raw.as_i64().map(|value| value != 0))
        .ok_or_else(|| conversion_error(format_args!("expected a boolean, got {raw}")))
}

/// Decodes a value from its text, such as a UUID.
///
/// # Errors
///
/// When the value is not a string or not the text of a `T`.
#[doc(hidden)]
pub fn decode_text<T>(raw: RawJson) -> Result<T, DrizzleError>
where
    T: FromStr,
    T::Err: fmt::Display,
{
    let text = raw
        .as_str()
        .ok_or_else(|| conversion_error(format_args!("expected a string, got {raw}")))?;
    text.parse().map_err(conversion_error)
}

/// Decodes a floating-point number, or its text: SQLite writes all digits of a
/// real, and an infinity, only as text.
///
/// # Errors
///
/// When the value is neither a number nor the text of one.
#[doc(hidden)]
pub fn decode_float<T>(raw: RawJson) -> Result<T, DrizzleError>
where
    T: FromStr<Err: fmt::Display> + DeserializeOwned,
{
    match raw {
        serde_json::Value::String(text) => text.parse().map_err(conversion_error),
        value => serde_json::from_value(value).map_err(conversion_error),
    }
}

/// Decodes a JSON column whose storage is text, such as a SQLite JSON
/// column.
///
/// A relational projection embeds such a column as a JSON string that holds
/// the document; this parses the string. A value that arrives already
/// embedded as JSON is decoded directly.
///
/// # Errors
///
/// When the document does not match `T`.
#[doc(hidden)]
pub fn decode_json_text<T: DeserializeOwned>(raw: RawJson) -> Result<T, DrizzleError> {
    match raw {
        serde_json::Value::String(text) => serde_json::from_str(&text),
        value => serde_json::from_value(value),
    }
    .map_err(|error| conversion_error(format_args!("invalid JSON: {error}")))
}

/// Decodes a PostgreSQL `bytea` column from a relational projection.
///
/// `json_build_object` renders `bytea` as its hex text, a JSON string such
/// as `"\\x0102"`, which serde cannot read as bytes. The generated decoder
/// converts the bytes into the field's type.
///
/// # Errors
///
/// When the value is not hex text.
pub fn decode_postgres_bytea(raw: RawJson) -> Result<Vec<u8>, DrizzleError> {
    let invalid = || conversion_error("expected bytea hex text");
    let serde_json::Value::String(text) = raw else {
        return Err(invalid());
    };
    // Decode in place: byte `i` is read from `2 + 2i` and `3 + 2i`, never
    // behind where it is written, so the text's buffer becomes the bytes.
    let mut buffer = text.into_bytes();
    let Some(hex_len) = buffer
        .strip_prefix(b"\\x")
        .map(<[u8]>::len)
        .filter(|len| len % 2 == 0)
    else {
        return Err(invalid());
    };
    let nibble = |digit: u8| char::from(digit).to_digit(16).ok_or_else(invalid);
    for i in 0..hex_len / 2 {
        // A hex digit is below 16, so a pair fits a byte.
        #[allow(clippy::cast_possible_truncation)]
        let byte = (nibble(buffer[2 + 2 * i])? << 4 | nibble(buffer[3 + 2 * i])?) as u8;
        buffer[i] = byte;
    }
    buffer.truncate(hex_len / 2);
    Ok(buffer)
}

/// Decodes an enum projected either as a JSON string (a native enum stored
/// by name) or as a JSON integer (an integer-backed enum).
///
/// # Errors
///
/// When the value is neither form, or names no variant of `T`.
#[doc(hidden)]
pub fn decode_enum<T>(raw: &RawJson) -> Result<T, DrizzleError>
where
    T: TryFrom<i64> + FromStr,
    <T as FromStr>::Err: fmt::Display,
{
    match raw {
        serde_json::Value::String(name) => name.parse().map_err(conversion_error),
        value => value
            .as_i64()
            .and_then(|value| T::try_from(value).ok())
            .ok_or_else(|| conversion_error(format_args!("{value} is no variant of the enum"))),
    }
}

struct JsonVec<T>(Vec<T>);

impl<'de, T> Deserialize<'de> for JsonVec<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct JsonVecVisitor<T>(PhantomData<T>);

        impl<'de, T> Visitor<'de> for JsonVecVisitor<T>
        where
            T: Deserialize<'de>,
        {
            type Value = JsonVec<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON array or null")
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonVec(Vec::new()))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonVec(Vec::new()))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(value) = seq.next_element::<Option<T>>()? {
                    if let Some(value) = value {
                        out.push(value);
                    }
                }
                Ok(JsonVec(out))
            }
        }

        deserializer.deserialize_any(JsonVecVisitor::<T>(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode<T>(
        json: &str,
        decode: fn(RawJson) -> Result<T, DrizzleError>,
    ) -> serde_json::Result<Option<T>> {
        struct Column<T>(fn(RawJson) -> Result<T, DrizzleError>);
        impl<'de, T> Visitor<'de> for Column<T> {
            type Value = Option<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a row")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<T>, A::Error> {
                map.next_key::<String>()?;
                decode_nullable_column(&mut map, "tags", self.0)
            }
        }
        let json = format!(r#"{{"tags":{json}}}"#);
        serde::Deserializer::deserialize_map(
            &mut serde_json::Deserializer::from_str(&json),
            Column(decode),
        )
    }

    #[test]
    fn json_text_columns_parse_the_embedded_document() {
        let numbers = decode_json_text::<Vec<i64>>;
        assert_eq!(decode(r#""[1,2]""#, numbers).unwrap(), Some(vec![1, 2]));
        assert_eq!(decode("[1,2]", numbers).unwrap(), Some(vec![1, 2]));
        assert_eq!(decode("null", numbers).unwrap(), None);
    }

    #[test]
    fn errors_name_the_column() {
        let error = decode(r#""oops""#, decode_json_text::<Vec<i64>>).unwrap_err();
        assert!(error.to_string().contains("field 'tags'"), "{error}");
    }

    #[test]
    fn enums_are_names_or_integers() {
        assert_eq!(
            decode("5", |raw| decode_enum::<i32>(&raw)).unwrap(),
            Some(5)
        );
        assert_eq!(
            decode(r#""6""#, |raw| decode_enum::<i32>(&raw)).unwrap(),
            Some(6)
        );
        assert!(decode("true", |raw| decode_enum::<i32>(&raw)).is_err());
    }

    #[test]
    fn booleans_are_booleans_or_integers() {
        assert_eq!(decode("true", decode_bool).unwrap(), Some(true));
        assert_eq!(decode("0", decode_bool).unwrap(), Some(false));
        assert!(decode(r#""yes""#, decode_bool).is_err());
    }

    #[test]
    fn bytea_is_hex_text() {
        let bytes = decode(r#""\\x01ff""#, decode_postgres_bytea).unwrap();
        assert_eq!(bytes, Some(vec![0x01, 0xff]));
        assert!(decode(r#""\\x01f""#, decode_postgres_bytea).is_err());
    }
}
