//! Row decoding and parameter encoding for the AWS Aurora Data API
//! (`aws-data-api` feature).
//!
//! The Data API (`aws-sdk-rdsdata`) talks HTTP, not the `PostgreSQL` wire
//! protocol, and returns rows as already-decoded [`Field`] values. So the
//! `postgres-types` `FromSql` impls do not apply; this module has its own
//! [`Row`] type and [`FromDrizzleRow`] impls that read `Field` variants
//! directly. The `drizzle` crate's Data API driver uses it, and
//! `#[PostgresTable]` generates row decoding against [`Row`] when the
//! feature is on.
//!
//! # Wire model
//!
//! * Requests: each param is encoded as [`SqlParameter`] = `{name, value: Field,
//!   type_hint: Option<TypeHint>}`. [`encode_param`] does this from
//!   [`PostgresValue`].
//! * Responses: each row is `Vec<Field>` matched positionally against
//!   column metadata.
//! * NULLs are signaled by `Field::IsNull(true)` rather than a sentinel value.
//!
//! # Type hints
//!
//! Values that travel as `StringValue` but need a server-side type (UUID,
//! JSON and JSONB, NUMERIC, DATE, TIME, TIMESTAMP) carry a [`TypeHint`], so
//! the parameter keeps its type.

#![cfg(feature = "aws-data-api")]

use crate::prelude::*;
use crate::values::PostgresValue;
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
use crate::values::temporal_text;
use aws_sdk_rdsdata::primitives::Blob;
use aws_sdk_rdsdata::types::{ArrayValue, ColumnMetadata, Field, SqlParameter, TypeHint};
use drizzle_core::error::DrizzleError;
use drizzle_core::row::{FromDrizzleRow, NullProbeRow};

/// A row returned from the AWS Aurora Data API.
///
/// Holds one [`Field`] per column. All rows of a result share their column
/// metadata.
#[derive(Debug, Clone)]
pub struct Row {
    fields: Vec<Field>,
    metadata: Arc<[ColumnMetadata]>,
}

impl Row {
    /// Creates a row from its fields and column metadata.
    #[must_use]
    pub const fn new(fields: Vec<Field>, metadata: Arc<[ColumnMetadata]>) -> Self {
        Self { fields, metadata }
    }

    /// Returns the number of columns.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.fields.len()
    }

    /// Returns whether the row has no columns.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Returns the fields, in column order.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Returns the metadata of the columns.
    #[must_use]
    pub fn metadata(&self) -> &[ColumnMetadata] {
        &self.metadata
    }

    /// Returns the name of the column at `offset`, if the metadata has it.
    #[must_use]
    pub fn column_name(&self, offset: usize) -> Option<&str> {
        self.metadata.get(offset).and_then(|m| m.name.as_deref())
    }

    /// Reads the column at `offset` (zero-based) as `T`.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the field at `offset`
    /// cannot be decoded into `T`.
    pub fn try_get<T>(&self, offset: usize) -> Result<T, DrizzleError>
    where
        T: FromDrizzleRow<Self>,
    {
        T::from_row_at(self, offset)
    }
}

/// Creates a [`Row`]. Same as [`Row::new`].
#[must_use]
pub const fn row_from_parts(values: Vec<Field>, metadata: Arc<[ColumnMetadata]>) -> Row {
    Row::new(values, metadata)
}

/// The field at `offset`; an error if the row is too short.
#[inline]
fn field_at(row: &Row, offset: usize) -> Result<&Field, DrizzleError> {
    row.fields.get(offset).ok_or_else(|| {
        DrizzleError::ConversionError(
            format!(
                "AWS Data API row has {} columns; tried to read column {}",
                row.fields.len(),
                offset
            )
            .into(),
        )
    })
}

/// Whether the field is NULL.
#[inline]
const fn field_is_null(field: &Field) -> bool {
    matches!(field, Field::IsNull(true))
}

fn unexpected<T>(field: &Field, expected: &'static str) -> Result<T, DrizzleError> {
    Err(DrizzleError::ConversionError(
        format!("AWS Data API: expected {expected}, got {field:?}").into(),
    ))
}

fn null_error<T>(expected: &'static str) -> Result<T, DrizzleError> {
    Err(DrizzleError::ConversionError(
        format!("AWS Data API: NULL value for non-nullable column of type {expected}").into(),
    ))
}

#[inline]
fn expect_long(field: &Field) -> Result<i64, DrizzleError> {
    match field {
        Field::LongValue(v) => Ok(*v),
        Field::IsNull(true) => null_error("integer"),
        _ => unexpected(field, "LongValue"),
    }
}

#[inline]
fn expect_double(field: &Field) -> Result<f64, DrizzleError> {
    match field {
        Field::DoubleValue(v) => Ok(*v),
        // A whole `real` or `double precision` value comes back as a long.
        Field::LongValue(v) => format!("{v}").parse::<f64>().map_err(|e| {
            DrizzleError::ConversionError(format!("Cannot convert i64 to f64: {e}").into())
        }),
        Field::IsNull(true) => null_error("float"),
        _ => unexpected(field, "DoubleValue"),
    }
}

#[inline]
fn double_to_f32(v: f64) -> Result<f32, DrizzleError> {
    format!("{v}").parse::<f32>().map_err(|e| {
        DrizzleError::ConversionError(format!("Cannot convert f64 to f32: {e}").into())
    })
}

#[inline]
fn expect_bool(field: &Field) -> Result<bool, DrizzleError> {
    match field {
        Field::BooleanValue(v) => Ok(*v),
        Field::IsNull(true) => null_error("bool"),
        _ => unexpected(field, "BooleanValue"),
    }
}

#[inline]
fn expect_string(field: &Field) -> Result<&str, DrizzleError> {
    match field {
        Field::StringValue(s) => Ok(s.as_str()),
        Field::IsNull(true) => null_error("string"),
        _ => unexpected(field, "StringValue"),
    }
}

#[inline]
fn expect_blob(field: &Field) -> Result<&[u8], DrizzleError> {
    match field {
        Field::BlobValue(b) => Ok(b.as_ref()),
        Field::IsNull(true) => null_error("blob"),
        _ => unexpected(field, "BlobValue"),
    }
}

#[inline]
fn expect_array(field: &Field) -> Result<&ArrayValue, DrizzleError> {
    match field {
        Field::ArrayValue(a) => Ok(a),
        Field::IsNull(true) => null_error("array"),
        _ => unexpected(field, "ArrayValue"),
    }
}

/// Whether the first field of a value of several columns is NULL.
fn null_probe(row: &Row, offset: usize) -> Result<bool, DrizzleError> {
    let field = field_at(row, offset)?;
    Ok(field_is_null(field))
}

/// Decodes an integer type from a long, with an error when it does not fit.
macro_rules! impl_int_leaf {
    ($($ty:ty),+ $(,)?) => { $(
        impl FromDrizzleRow<Row> for $ty {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                let v = expect_long(field_at(row, offset)?)?;
                <$ty>::try_from(v).map_err(|e| {
                    DrizzleError::ConversionError(
                        format!("AWS Data API: int {v} does not fit {}: {e}", stringify!($ty))
                            .into(),
                    )
                })
            }
        }

        impl FromDrizzleRow<Row> for Option<$ty> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                let field = field_at(row, offset)?;
                if field_is_null(field) {
                    return Ok(None);
                }
                let v = expect_long(field)?;
                <$ty>::try_from(v)
                    .map(Some)
                    .map_err(|e| {
                        DrizzleError::ConversionError(
                            format!(
                                "AWS Data API: int {v} does not fit {}: {e}",
                                stringify!($ty)
                            )
                            .into(),
                        )
                    })
            }
        }
    )+ };
}

impl_int_leaf!(i8, i16, i32, i64, u8, u16, u32);

// f32/f64

impl FromDrizzleRow<Row> for f64 {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        expect_double(field_at(row, offset)?)
    }
}

impl FromDrizzleRow<Row> for Option<f64> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        expect_double(field).map(Some)
    }
}

impl FromDrizzleRow<Row> for f32 {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        double_to_f32(expect_double(field_at(row, offset)?)?)
    }
}

impl FromDrizzleRow<Row> for Option<f32> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        expect_double(field).and_then(double_to_f32).map(Some)
    }
}

// bool

impl FromDrizzleRow<Row> for bool {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        expect_bool(field_at(row, offset)?)
    }
}

impl FromDrizzleRow<Row> for Option<bool> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        expect_bool(field).map(Some)
    }
}

// String

impl FromDrizzleRow<Row> for String {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        expect_string(field_at(row, offset)?).map(ToString::to_string)
    }
}

impl FromDrizzleRow<Row> for Option<String> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        expect_string(field).map(|s| Some(s.to_string()))
    }
}

// Vec<u8>

impl FromDrizzleRow<Row> for Vec<u8> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        expect_blob(field_at(row, offset)?).map(<[u8]>::to_vec)
    }
}

impl FromDrizzleRow<Row> for Option<Vec<u8>> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        expect_blob(field).map(|b| Some(b.to_vec()))
    }
}

// A BYTEA of exactly N bytes.

impl<const N: usize> FromDrizzleRow<Row> for [u8; N] {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let bytes = expect_blob(field_at(row, offset)?)?;
        Self::try_from(bytes).map_err(|_| {
            DrizzleError::ConversionError(
                format!(
                    "AWS Data API: expected {N} bytes for [u8; {N}], got {}",
                    bytes.len()
                )
                .into(),
            )
        })
    }
}

impl<const N: usize> FromDrizzleRow<Row> for Option<[u8; N]> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        let field = field_at(row, offset)?;
        if field_is_null(field) {
            return Ok(None);
        }
        <[u8; N] as FromDrizzleRow<Row>>::from_row_at(row, offset).map(Some)
    }
}

#[cfg(feature = "serde")]
mod serde_impls {
    use super::{
        DrizzleError, FromDrizzleRow, Row, expect_string, field_at, field_is_null, format,
    };

    impl FromDrizzleRow<Row> for serde_json::Value {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let s = expect_string(field_at(row, offset)?)?;
            serde_json::from_str(s).map_err(|e| {
                DrizzleError::ConversionError(format!("AWS Data API json: {e}").into())
            })
        }
    }

    impl FromDrizzleRow<Row> for Option<serde_json::Value> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            let s = expect_string(field)?;
            serde_json::from_str(s).map(Some).map_err(|e| {
                DrizzleError::ConversionError(format!("AWS Data API json: {e}").into())
            })
        }
    }

    // The Data API returns `json`/`jsonb` columns as JSON text.
    impl<T: serde::de::DeserializeOwned> FromDrizzleRow<Row> for drizzle_core::Json<T> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            Self::from_json_str(expect_string(field_at(row, offset)?)?)
        }
    }

    impl<T: serde::de::DeserializeOwned> FromDrizzleRow<Row> for Option<drizzle_core::Json<T>> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            drizzle_core::Json::from_json_str(expect_string(field)?).map(Some)
        }
    }
}

/// The elements of a flat array returned as the `ArrayValue` variant
/// `variant` (nested arrays are not supported here; flat arrays are the
/// common case for the Aurora Data API). The SDK models elements as
/// `Option<T>`.
fn array_elements<'a, T>(
    array: &'a ArrayValue,
    variant: &'static str,
    elements: impl FnOnce(&'a ArrayValue) -> Option<&'a [Option<T>]>,
) -> Result<&'a [Option<T>], DrizzleError> {
    elements(array).ok_or_else(|| {
        DrizzleError::ConversionError(
            format!("AWS Data API array: expected {variant}, got {array:?}").into(),
        )
    })
}

/// A null element in a non-nullable `Vec<T>` target is a conversion error,
/// matching scalar null handling.
fn non_null_element<T>(value: Option<T>, variant: &'static str) -> Result<T, DrizzleError> {
    value.ok_or_else(|| {
        DrizzleError::ConversionError(
            format!("AWS Data API array: null element in {variant}").into(),
        )
    })
}

/// Decodes `Vec<$ty>` and `Vec<Option<$ty>>` (and their `Option`s) from the
/// `$variant` array, converting each element with `$transform`.
///
/// The Data API drops NULL elements from the arrays it returns, so a
/// `Vec<Option<$ty>>` reads the array without them.
macro_rules! impl_array_leaf {
    ($ty:ty, $variant:ident, $transform:expr) => {
        impl FromDrizzleRow<Row> for Vec<$ty> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                <Vec<Option<$ty>> as FromDrizzleRow<Row>>::from_row_at(row, offset)?
                    .into_iter()
                    .map(|value| non_null_element(value, stringify!($variant)))
                    .collect()
            }
        }

        impl FromDrizzleRow<Row> for Option<Vec<$ty>> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                if field_is_null(field_at(row, offset)?) {
                    return Ok(None);
                }
                <Vec<$ty> as FromDrizzleRow<Row>>::from_row_at(row, offset).map(Some)
            }
        }

        impl FromDrizzleRow<Row> for Vec<Option<$ty>> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                let field = field_at(row, offset)?;
                if field_is_null(field) {
                    return null_error::<Self>("array");
                }
                let elements = array_elements(
                    expect_array(field)?,
                    stringify!($variant),
                    |array| match array {
                        ArrayValue::$variant(values) => Some(values.as_slice()),
                        _ => None,
                    },
                )?;
                elements
                    .iter()
                    .cloned()
                    .map(|value| value.map($transform).transpose())
                    .collect()
            }
        }

        impl FromDrizzleRow<Row> for Option<Vec<Option<$ty>>> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                if field_is_null(field_at(row, offset)?) {
                    return Ok(None);
                }
                <Vec<Option<$ty>> as FromDrizzleRow<Row>>::from_row_at(row, offset).map(Some)
            }
        }
    };
}

// Narrowed integer arrays read `LongValues` + TryFrom
impl_array_leaf!(i64, LongValues, |v: i64| Ok::<i64, DrizzleError>(v));
impl_array_leaf!(i32, LongValues, |v: i64| i32::try_from(v).map_err(|e| {
    DrizzleError::ConversionError(format!("i32 narrow: {e}").into())
}));
impl_array_leaf!(i16, LongValues, |v: i64| i16::try_from(v).map_err(|e| {
    DrizzleError::ConversionError(format!("i16 narrow: {e}").into())
}));

impl_array_leaf!(f64, DoubleValues, |v: f64| Ok::<f64, DrizzleError>(v));
impl_array_leaf!(f32, DoubleValues, double_to_f32);
impl_array_leaf!(bool, BooleanValues, |v: bool| Ok::<bool, DrizzleError>(v));
impl_array_leaf!(
    String,
    StringValues,
    |v: String| Ok::<String, DrizzleError>(v)
);

/// Types read from the text `PostgreSQL` prints.
#[cfg(any(
    feature = "chrono",
    feature = "time",
    feature = "jiff",
    feature = "uuid",
    feature = "rust-decimal",
    feature = "bit-vec",
    feature = "cidr",
    feature = "geo-types",
))]
mod text_impls {
    use super::{
        ArrayValue, DrizzleError, FromDrizzleRow, Row, String, Vec, array_elements, expect_array,
        expect_string, field_at, field_is_null, format, non_null_element, null_error,
    };
    use crate::values::FromPostgresText;

    /// Decodes a column that the Data API returns as the text `PostgreSQL` prints.
    ///
    /// The Data API returns a `timestamptz` converted to UTC without an offset,
    /// which reads as UTC. Two of its quirks are decoded as returned: it drops
    /// ` BC` from a `timestamp` with fractional seconds, which then reads as the
    /// AD year, and it cuts `time` fractions to milliseconds. A `timetz` column
    /// is an error: the Data API has already converted it to UTC and dropped its
    /// offset.
    fn text_at<T: FromPostgresText>(row: &Row, offset: usize) -> Result<T, DrizzleError> {
        let column_type = row
            .metadata
            .get(offset)
            .and_then(|column| column.type_name.as_deref());
        if column_type == Some("timetz") {
            return Err(DrizzleError::ConversionError(
                "Column type \"time with time zone\" is not supported with the aws-data-api driver: \
                 Data API converts `timetz` values to UTC dropping their offset and accepts no \
                 per-query result formats"
                    .into(),
            ));
        }
        text_value(expect_string(field_at(row, offset)?)?)
    }

    fn text_value<T: FromPostgresText>(text: &str) -> Result<T, DrizzleError> {
        T::from_postgres_text(text)
            .map_err(|error| DrizzleError::ConversionError(format!("AWS Data API: {error}").into()))
    }

    /// Decodes [`FromPostgresText`] types, and arrays of them.
    macro_rules! impl_text_leaf {
        ($($ty:ty),+ $(,)?) => {$(
            impl FromDrizzleRow<Row> for $ty {
                const COLUMN_COUNT: usize = 1;
                fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                    text_at(row, offset)
                }
            }

            impl FromDrizzleRow<Row> for Option<$ty> {
                const COLUMN_COUNT: usize = 1;
                fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
                    if field_is_null(field_at(row, offset)?) {
                        return Ok(None);
                    }
                    text_at(row, offset).map(Some)
                }
            }

            impl_array_leaf!($ty, StringValues, |text: String| text_value(&text));
        )+};
    }

    #[cfg(feature = "chrono")]
    impl_text_leaf!(
        chrono::NaiveDate,
        chrono::NaiveTime,
        chrono::NaiveDateTime,
        chrono::DateTime<chrono::Utc>,
        chrono::DateTime<chrono::FixedOffset>,
        chrono::Duration,
    );

    #[cfg(feature = "time")]
    impl_text_leaf!(
        time::Date,
        time::Time,
        time::PrimitiveDateTime,
        time::OffsetDateTime,
        time::Duration,
    );

    #[cfg(feature = "jiff")]
    impl_text_leaf!(
        jiff::civil::Date,
        jiff::civil::Time,
        jiff::civil::DateTime,
        jiff::Timestamp,
    );

    #[cfg(feature = "uuid")]
    impl_text_leaf!(uuid::Uuid);

    #[cfg(feature = "rust-decimal")]
    impl_text_leaf!(rust_decimal::Decimal);

    #[cfg(feature = "bit-vec")]
    impl_text_leaf!(bit_vec::BitVec);

    #[cfg(feature = "cidr")]
    impl_text_leaf!(cidr::IpInet, cidr::IpCidr, core::net::IpAddr);

    // `(x,y)`, `[(x,y),...]` and the like; PostGIS's WKT is an error.
    #[cfg(feature = "geo-types")]
    impl_text_leaf!(
        geo_types::Point<f64>,
        geo_types::LineString<f64>,
        geo_types::Rect<f64>,
    );
}

// The Data API returns decoded `Field`s, so the `FromSql` impls of these crates
// do not apply: decode a `String` or `Vec<u8>` and convert it.

#[cfg(feature = "arrayvec")]
mod arrayvec_impls {
    use super::{
        DrizzleError, FromDrizzleRow, Row, expect_blob, expect_string, field_at, field_is_null,
        format,
    };

    impl<const N: usize> FromDrizzleRow<Row> for arrayvec::ArrayString<N> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let s = expect_string(field_at(row, offset)?)?;
            Self::from(s).map_err(|_| {
                DrizzleError::ConversionError(
                    format!(
                        "AWS Data API: string length {} exceeds ArrayString capacity {}",
                        s.len(),
                        N
                    )
                    .into(),
                )
            })
        }
    }

    impl<const N: usize> FromDrizzleRow<Row> for Option<arrayvec::ArrayString<N>> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            <arrayvec::ArrayString<N> as FromDrizzleRow<Row>>::from_row_at(row, offset).map(Some)
        }
    }

    impl<const N: usize> FromDrizzleRow<Row> for arrayvec::ArrayVec<u8, N> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let bytes = expect_blob(field_at(row, offset)?)?;
            Self::try_from(bytes).map_err(|_| {
                DrizzleError::ConversionError(
                    format!(
                        "AWS Data API: byte length {} exceeds ArrayVec capacity {}",
                        bytes.len(),
                        N
                    )
                    .into(),
                )
            })
        }
    }

    impl<const N: usize> FromDrizzleRow<Row> for Option<arrayvec::ArrayVec<u8, N>> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            <arrayvec::ArrayVec<u8, N> as FromDrizzleRow<Row>>::from_row_at(row, offset).map(Some)
        }
    }
}

#[cfg(feature = "bytes")]
mod bytes_impls {
    use super::{DrizzleError, FromDrizzleRow, Row, expect_blob, field_at, field_is_null};

    impl FromDrizzleRow<Row> for bytes::Bytes {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            expect_blob(field_at(row, offset)?).map(Self::copy_from_slice)
        }
    }

    impl FromDrizzleRow<Row> for Option<bytes::Bytes> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            expect_blob(field).map(|b| Some(bytes::Bytes::copy_from_slice(b)))
        }
    }

    impl FromDrizzleRow<Row> for bytes::BytesMut {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            expect_blob(field_at(row, offset)?).map(Self::from)
        }
    }

    impl FromDrizzleRow<Row> for Option<bytes::BytesMut> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            expect_blob(field).map(|b| Some(bytes::BytesMut::from(b)))
        }
    }
}

#[cfg(feature = "compact-str")]
mod compact_str_impls {
    use super::{DrizzleError, FromDrizzleRow, Row, expect_string, field_at, field_is_null};

    impl FromDrizzleRow<Row> for compact_str::CompactString {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let s = expect_string(field_at(row, offset)?)?;
            Ok(Self::new(s))
        }
    }

    impl FromDrizzleRow<Row> for Option<compact_str::CompactString> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            let s = expect_string(field)?;
            Ok(Some(compact_str::CompactString::new(s)))
        }
    }
}

#[cfg(feature = "smallvec")]
mod smallvec_impls {
    use super::{DrizzleError, FromDrizzleRow, Row, expect_blob, field_at, field_is_null};

    impl<const N: usize> FromDrizzleRow<Row> for smallvec::SmallVec<[u8; N]> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let bytes = expect_blob(field_at(row, offset)?)?;
            Ok(Self::from_slice(bytes))
        }
    }

    impl<const N: usize> FromDrizzleRow<Row> for Option<smallvec::SmallVec<[u8; N]>> {
        const COLUMN_COUNT: usize = 1;
        fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
            let field = field_at(row, offset)?;
            if field_is_null(field) {
                return Ok(None);
            }
            let bytes = expect_blob(field)?;
            Ok(Some(smallvec::SmallVec::from_slice(bytes)))
        }
    }
}

impl<T> FromDrizzleRow<Row> for Option<T>
where
    T: NullProbeRow<Row>,
{
    const COLUMN_COUNT: usize = T::COLUMN_COUNT;

    fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
        if T::is_null_at(row, offset)? {
            return Ok(None);
        }
        T::from_row_at(row, offset).map(Some)
    }
}

/// Whether the field at `offset` is NULL. The `NullProbeRow` impls of select
/// models call it.
///
/// # Errors
///
/// Returns [`DrizzleError::ConversionError`] when `offset` is out of bounds
/// for the row.
pub fn is_null_at(row: &Row, offset: usize) -> Result<bool, DrizzleError> {
    null_probe(row, offset)
}

/// Encodes a [`PostgresValue`] as a Data API [`SqlParameter`] named `name`,
/// with the matching [`Field`] variant and, where needed, a [`TypeHint`].
///
/// Arrays are sent as the text of a PostgreSQL array literal, because the
/// Data API does not accept array parameters.
pub fn encode_param(name: impl Into<String>, value: &PostgresValue<'_>) -> SqlParameter {
    let (field, hint) = encode_field(value);
    let mut builder = SqlParameter::builder().name(name).value(field);
    if let Some(h) = hint {
        builder = builder.type_hint(h);
    }
    builder.build()
}

/// A date, as [`temporal_text`] writes it.
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
fn date_field(date: temporal_text::Ymd) -> Option<(Field, Option<TypeHint>)> {
    Some((
        Field::StringValue(temporal_text::format_date(date)),
        Some(TypeHint::Date),
    ))
}

/// A time of day, as [`temporal_text`] writes it.
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
fn time_field(time: temporal_text::Hms) -> Option<(Field, Option<TypeHint>)> {
    Some((
        Field::StringValue(temporal_text::format_time(time)),
        Some(TypeHint::Time),
    ))
}

/// A date and time as `YYYY-MM-DD HH:MM:SS[.fraction]`, the text the
/// TIMESTAMP type hint reads. A `timestamptz` value is sent as its UTC date
/// and time.
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
fn timestamp_field(
    date: temporal_text::Ymd,
    time: temporal_text::Hms,
) -> Option<(Field, Option<TypeHint>)> {
    Some((
        Field::StringValue(temporal_text::format_timestamp(date, time)),
        Some(TypeHint::Timestamp),
    ))
}

#[cfg(feature = "chrono")]
fn encode_chrono_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    use temporal_text::{chrono_hms, chrono_ymd};
    match value {
        PostgresValue::Date(d) => date_field(chrono_ymd(*d)),
        PostgresValue::Time(t) => time_field(chrono_hms(*t)),
        PostgresValue::Timestamp(ts) => {
            timestamp_field(chrono_ymd(ts.date()), chrono_hms(ts.time()))
        }
        PostgresValue::TimestampTz(ts) => {
            let utc = ts.naive_utc();
            timestamp_field(chrono_ymd(utc.date()), chrono_hms(utc.time()))
        }
        PostgresValue::Interval(dur) => Some((
            Field::StringValue(temporal_text::format_interval(
                dur.num_seconds(),
                dur.subsec_nanos(),
            )),
            None,
        )),
        _ => None,
    }
}

#[cfg(feature = "time")]
fn encode_time_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    use temporal_text::{time_hms, time_ymd};
    match value {
        PostgresValue::TimeDate(d) => date_field(time_ymd(*d)),
        PostgresValue::TimeTime(t) => time_field(time_hms(*t)),
        PostgresValue::TimeTimestamp(ts) => {
            timestamp_field(time_ymd(ts.date()), time_hms(ts.time()))
        }
        PostgresValue::TimeTimestampTz(ts) => {
            // `time` holds years up to 9999, which its UTC value can pass.
            let (date, time) = temporal_text::to_utc(
                time_ymd(ts.date()),
                time_hms(ts.time()),
                ts.offset().whole_seconds(),
            );
            timestamp_field(date, time)
        }
        PostgresValue::TimeInterval(dur) => Some((
            Field::StringValue(temporal_text::format_interval(
                dur.whole_seconds(),
                dur.subsec_nanoseconds(),
            )),
            None,
        )),
        _ => None,
    }
}

#[cfg(feature = "jiff")]
fn encode_jiff_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    use temporal_text::{jiff_hms, jiff_ymd};
    match value {
        PostgresValue::JiffDate(d) => date_field(jiff_ymd(*d)),
        PostgresValue::JiffTime(t) => time_field(jiff_hms(*t)),
        PostgresValue::JiffDateTime(dt) => {
            timestamp_field(jiff_ymd(dt.date()), jiff_hms(dt.time()))
        }
        PostgresValue::JiffTimestamp(ts) => {
            let utc = jiff::tz::Offset::UTC.to_datetime(*ts);
            timestamp_field(jiff_ymd(utc.date()), jiff_hms(utc.time()))
        }
        _ => None,
    }
}

#[cfg(feature = "cidr")]
fn encode_cidr_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    match value {
        PostgresValue::Inet(net) => Some((Field::StringValue(net.to_string()), None)),
        PostgresValue::Cidr(net) => Some((Field::StringValue(net.to_string()), None)),
        PostgresValue::MacAddr(mac) => Some((
            Field::StringValue(format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
            )),
            None,
        )),
        PostgresValue::MacAddr8(mac) => Some((
            Field::StringValue(format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], mac[6], mac[7]
            )),
            None,
        )),
        _ => None,
    }
}

#[cfg(feature = "geo-types")]
fn encode_geo_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    match value {
        PostgresValue::Point(p) => {
            Some((Field::StringValue(format!("({},{})", p.x(), p.y())), None))
        }
        PostgresValue::LineString(line) => {
            let coords: Vec<String> = line
                .coords()
                .map(|c| format!("({},{})", c.x, c.y))
                .collect();
            Some((Field::StringValue(format!("[{}]", coords.join(","))), None))
        }
        PostgresValue::Rect(r) => Some((
            Field::StringValue(format!(
                "(({},{}),({},{}))",
                r.min().x,
                r.min().y,
                r.max().x,
                r.max().y
            )),
            None,
        )),
        _ => None,
    }
}

#[cfg(feature = "bit-vec")]
fn encode_bitvec_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    match value {
        PostgresValue::BitVec(bv) => {
            let s: String = bv.iter().map(|b| if b { '1' } else { '0' }).collect();
            Some((Field::StringValue(s), None))
        }
        _ => None,
    }
}

fn encode_core_field(value: &PostgresValue<'_>) -> Option<(Field, Option<TypeHint>)> {
    match value {
        PostgresValue::Null => Some((Field::IsNull(true), None)),
        PostgresValue::Smallint(v) => Some((Field::LongValue(i64::from(*v)), None)),
        PostgresValue::Integer(v) => Some((Field::LongValue(i64::from(*v)), None)),
        PostgresValue::Bigint(v) => Some((Field::LongValue(*v), None)),
        PostgresValue::Real(v) => Some((Field::DoubleValue(f64::from(*v)), None)),
        PostgresValue::DoublePrecision(v) => Some((Field::DoubleValue(*v), None)),
        PostgresValue::Boolean(v) => Some((Field::BooleanValue(*v), None)),
        PostgresValue::Text(s) => Some((Field::StringValue(s.to_string()), None)),
        PostgresValue::Bytea(b) => Some((Field::BlobValue(Blob::new(b.to_vec())), None)),
        #[cfg(feature = "rust-decimal")]
        PostgresValue::Numeric(d) => {
            Some((Field::StringValue(d.to_string()), Some(TypeHint::Decimal)))
        }
        #[cfg(feature = "uuid")]
        PostgresValue::Uuid(u) => Some((Field::StringValue(u.to_string()), Some(TypeHint::Uuid))),
        #[cfg(feature = "serde")]
        PostgresValue::Json(v) | PostgresValue::Jsonb(v) => {
            Some((Field::StringValue(v.to_string()), Some(TypeHint::Json)))
        }
        PostgresValue::Enum(e) => Some((Field::StringValue(e.variant_name().to_string()), None)),
        PostgresValue::Array(items) => Some((encode_array(items), None)),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// The [`Field`] and [`TypeHint`] of a value.
fn encode_field(value: &PostgresValue<'_>) -> (Field, Option<TypeHint>) {
    use PostgresValue as V;
    // Every variant is routed to its encoder by name, so a new variant fails
    // to compile here instead of being sent as NULL.
    let encoded = match value {
        V::Null
        | V::Smallint(_)
        | V::Integer(_)
        | V::Bigint(_)
        | V::Real(_)
        | V::DoublePrecision(_)
        | V::Text(_)
        | V::Bytea(_)
        | V::Boolean(_)
        | V::Enum(_)
        | V::Array(_) => encode_core_field(value),
        #[cfg(feature = "rust-decimal")]
        V::Numeric(_) => encode_core_field(value),
        #[cfg(feature = "uuid")]
        V::Uuid(_) => encode_core_field(value),
        #[cfg(feature = "serde")]
        V::Json(_) | V::Jsonb(_) => encode_core_field(value),
        #[cfg(feature = "chrono")]
        V::Date(_) | V::Time(_) | V::Timestamp(_) | V::TimestampTz(_) | V::Interval(_) => {
            encode_chrono_field(value)
        }
        #[cfg(feature = "time")]
        V::TimeDate(_)
        | V::TimeTime(_)
        | V::TimeTimestamp(_)
        | V::TimeTimestampTz(_)
        | V::TimeInterval(_) => encode_time_field(value),
        #[cfg(feature = "jiff")]
        V::JiffDate(_) | V::JiffTime(_) | V::JiffDateTime(_) | V::JiffTimestamp(_) => {
            encode_jiff_field(value)
        }
        #[cfg(feature = "cidr")]
        V::Inet(_) | V::Cidr(_) | V::MacAddr(_) | V::MacAddr8(_) => encode_cidr_field(value),
        #[cfg(feature = "geo-types")]
        V::Point(_) | V::LineString(_) | V::Rect(_) => encode_geo_field(value),
        #[cfg(feature = "bit-vec")]
        V::BitVec(_) => encode_bitvec_field(value),
    };
    encoded.unwrap_or_else(|| unreachable!("each encoder handles the variants routed to it"))
}

/// Encodes an array as the text of a PostgreSQL array literal (`{1,2}`).
///
/// The Data API rejects array parameters ("Array parameters are not
/// supported"), so the array goes as a string, which the server parses into
/// the column's array type. Numbers and booleans are written bare; other
/// elements are encoded as a scalar parameter would be, then quoted.
fn encode_array(items: &[PostgresValue<'_>]) -> Field {
    let mut literal = String::new();
    write_array_literal(&mut literal, items);
    Field::StringValue(literal)
}

fn write_array_literal(out: &mut String, items: &[PostgresValue<'_>]) {
    use core::fmt::Write as _;

    // `box` is the one built-in type whose arrays separate elements with `;`.
    #[cfg(feature = "geo-types")]
    let delimiter = if matches!(items.first(), Some(PostgresValue::Rect(_))) {
        ';'
    } else {
        ','
    };
    #[cfg(not(feature = "geo-types"))]
    let delimiter = ',';

    out.push('{');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(delimiter);
        }
        // Common element types are written straight from the borrowed value;
        // the rest go through their scalar encoder.
        match item {
            PostgresValue::Array(inner) => write_array_literal(out, inner),
            PostgresValue::Null => out.push_str("NULL"),
            PostgresValue::Smallint(v) => {
                let _ = write!(out, "{v}");
            }
            PostgresValue::Integer(v) => {
                let _ = write!(out, "{v}");
            }
            PostgresValue::Bigint(v) => {
                let _ = write!(out, "{v}");
            }
            PostgresValue::Boolean(v) => out.push(if *v { 't' } else { 'f' }),
            PostgresValue::Text(text) => push_array_element(out, text),
            PostgresValue::Bytea(bytes) => push_bytea_element(out, bytes),
            _ => match encode_field(item).0 {
                Field::IsNull(_) => out.push_str("NULL"),
                Field::StringValue(text) => push_array_element(out, &text),
                Field::LongValue(v) => {
                    let _ = write!(out, "{v}");
                }
                Field::DoubleValue(v) => {
                    let _ = write!(out, "{v}");
                }
                Field::BooleanValue(v) => out.push(if v { 't' } else { 'f' }),
                Field::BlobValue(blob) => push_bytea_element(out, blob.as_ref()),
                other => unreachable!("scalar encoders never produce {other:?}"),
            },
        }
    }
    out.push('}');
}

/// Writes a `bytea` element as quoted hex text (`"\\x0102"`).
fn push_bytea_element(out: &mut String, bytes: &[u8]) {
    use core::fmt::Write as _;

    out.reserve(4 + bytes.len() * 2);
    // The `\x` prefix, its backslash escaped inside the quotes.
    out.push_str("\"\\\\x");
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out.push('"');
}

/// Writes one array element, double-quoted with `\` and `"` escaped.
fn push_array_element(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[cfg(any(
        feature = "geo-types",
        feature = "chrono",
        feature = "time",
        feature = "jiff"
    ))]
    fn text_row(text: &str) -> Row {
        Row::new(
            vec![Field::StringValue(text.to_string())],
            Arc::from(Vec::new()),
        )
    }

    #[cfg(feature = "geo-types")]
    #[test]
    fn linestring_decodes_open_and_closed_paths() {
        use geo_types::{Coord, LineString};

        for (text, expected) in [
            ("[(1,2),(3,4)]", vec![(1.0, 2.0), (3.0, 4.0)]),
            ("((1,2),(3,4))", vec![(1.0, 2.0), (3.0, 4.0)]),
            ("[(1.5,-2)]", vec![(1.5, -2.0)]),
        ] {
            let line = <LineString<f64> as FromDrizzleRow<Row>>::from_row_at(&text_row(text), 0)
                .unwrap_or_else(|e| panic!("{text}: {e}"));
            let expected: Vec<Coord<f64>> =
                expected.into_iter().map(|(x, y)| Coord { x, y }).collect();
            assert_eq!(line.0, expected, "{text}");
        }

        // What `encode_field` writes decodes back to the same line.
        let line = LineString::from(vec![(0.5, 1.0), (2.0, -3.25)]);
        let (Field::StringValue(text), _) = encode_field(&PostgresValue::LineString(line.clone()))
        else {
            panic!("expected text");
        };
        let decoded =
            <LineString<f64> as FromDrizzleRow<Row>>::from_row_at(&text_row(&text), 0).unwrap();
        assert_eq!(decoded, line);
    }

    #[cfg(all(feature = "chrono", feature = "cidr", feature = "geo-types"))]
    #[test]
    fn arrays_of_values_sent_as_text_decode() {
        fn decode<T: FromDrizzleRow<Row>>(texts: &[&str]) -> Result<T, DrizzleError> {
            let array = ArrayValue::StringValues(
                texts.iter().map(|text| Some((*text).to_string())).collect(),
            );
            T::from_row_at(
                &Row::new(vec![Field::ArrayValue(array)], Arc::from(Vec::new())),
                0,
            )
        }

        assert_eq!(
            decode::<Vec<chrono::Duration>>(&["01:30:00", "-00:00:00.5"]).unwrap(),
            [
                chrono::Duration::minutes(90),
                chrono::Duration::milliseconds(-500)
            ]
        );
        assert_eq!(
            decode::<Vec<core::net::IpAddr>>(&["10.0.0.1", "::1"]).unwrap(),
            [
                core::net::IpAddr::from([10, 0, 0, 1]),
                core::net::Ipv6Addr::LOCALHOST.into()
            ]
        );
        assert_eq!(
            decode::<Option<Vec<Option<geo_types::Point<f64>>>>>(&["(1,-2.5)"]).unwrap(),
            Some(vec![Some(geo_types::Point::new(1.0, -2.5))])
        );
        assert!(decode::<Vec<core::net::IpAddr>>(&["10.0.0.1/8"]).is_err());
        assert!(decode::<Vec<geo_types::Point<f64>>>(&["(1,2),(3,4)"]).is_err());
    }

    #[cfg(feature = "chrono")]
    #[test]
    fn chrono_interval_round_trips_sub_second_values() {
        for millis in [1_500, -750, 0, 86_400_250] {
            let duration = chrono::Duration::milliseconds(millis);
            let (Field::StringValue(text), _) = encode_field(&PostgresValue::Interval(duration))
            else {
                panic!("expected text");
            };
            let decoded =
                <chrono::Duration as FromDrizzleRow<Row>>::from_row_at(&text_row(&text), 0)
                    .unwrap();
            assert_eq!(decoded, duration, "{text}");
        }
    }

    #[cfg(feature = "time")]
    #[test]
    fn time_interval_round_trips_sub_second_values() {
        for millis in [1_500_i64, -750, 0] {
            let duration = time::Duration::milliseconds(millis);
            let (Field::StringValue(text), _) =
                encode_field(&PostgresValue::TimeInterval(duration))
            else {
                panic!("expected text");
            };
            let decoded =
                <time::Duration as FromDrizzleRow<Row>>::from_row_at(&text_row(&text), 0).unwrap();
            assert_eq!(decoded, duration, "{text}");
        }
    }

    #[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
    fn encoded(value: &PostgresValue<'_>) -> (String, Option<TypeHint>) {
        let (Field::StringValue(text), hint) = encode_field(value) else {
            panic!("expected text for {value:?}");
        };
        (text, hint)
    }

    // PostgreSQL writes a year past 9999 with more digits and a year before
    // 1 AD as `<year> BC` (year 0 is 1 BC); a value outside years 1 to 9999
    // is sent and read in those forms.
    #[cfg(feature = "chrono")]
    #[test]
    fn chrono_dates_outside_years_1_to_9999_round_trip() {
        use chrono::{NaiveDate, NaiveDateTime};

        for (date, text) in [
            (NaiveDate::from_ymd_opt(1, 1, 1).unwrap(), "0001-01-01"),
            (NaiveDate::from_ymd_opt(99, 12, 31).unwrap(), "0099-12-31"),
            (NaiveDate::from_ymd_opt(9999, 12, 31).unwrap(), "9999-12-31"),
            (NaiveDate::from_ymd_opt(10000, 1, 1).unwrap(), "10000-01-01"),
            (NaiveDate::from_ymd_opt(0, 1, 1).unwrap(), "0001-01-01 BC"),
            (NaiveDate::from_ymd_opt(-1, 6, 30).unwrap(), "0002-06-30 BC"),
        ] {
            assert_eq!(
                encoded(&PostgresValue::Date(date)),
                (text.to_string(), Some(TypeHint::Date))
            );
            let decoded = <NaiveDate as FromDrizzleRow<Row>>::from_row_at(&text_row(text), 0);
            assert_eq!(decoded.unwrap(), date, "{text}");
        }

        let bc = NaiveDate::from_ymd_opt(0, 1, 1)
            .unwrap()
            .and_hms_micro_opt(12, 0, 0, 5)
            .unwrap();
        assert_eq!(
            encoded(&PostgresValue::Timestamp(bc)),
            (
                "0001-01-01 12:00:00.000005 BC".to_string(),
                Some(TypeHint::Timestamp)
            )
        );
        let decoded = <NaiveDateTime as FromDrizzleRow<Row>>::from_row_at(
            &text_row("0001-01-01 12:00:00.000005 BC"),
            0,
        );
        assert_eq!(decoded.unwrap(), bc);
    }

    // The TIMESTAMP type hint reads `YYYY-MM-DD HH:MM:SS[.fraction]`, so a
    // `timestamptz` goes as its UTC date and time, not RFC 3339.
    #[cfg(feature = "chrono")]
    #[test]
    fn chrono_timestamptz_sends_utc_date_and_time() {
        use chrono::{DateTime, FixedOffset, Utc};

        let zoned: DateTime<FixedOffset> = "2020-01-01T05:30:00.25+05:30".parse().unwrap();
        assert_eq!(
            encoded(&PostgresValue::TimestampTz(zoned)),
            (
                "2020-01-01 00:00:00.25".to_string(),
                Some(TypeHint::Timestamp)
            )
        );
        // The Data API returns a `timestamptz` in UTC without an offset.
        let decoded = <DateTime<Utc> as FromDrizzleRow<Row>>::from_row_at(
            &text_row("2020-01-01 00:00:00.25"),
            0,
        );
        assert_eq!(decoded.unwrap(), zoned.with_timezone(&Utc));
        let lmt = <DateTime<FixedOffset> as FromDrizzleRow<Row>>::from_row_at(
            &text_row("1800-01-01 05:53:28+05:53:28"),
            0,
        );
        assert_eq!(
            lmt.unwrap().with_timezone(&Utc),
            "1800-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
    }

    #[cfg(feature = "time")]
    #[test]
    fn time_values_send_padded_utc_text() {
        use time::macros::{date, datetime, time};

        assert_eq!(
            encoded(&PostgresValue::TimeTime(time!(1:02:03.000004))),
            ("01:02:03.000004".to_string(), Some(TypeHint::Time))
        );
        assert_eq!(
            encoded(&PostgresValue::TimeTimestampTz(
                datetime!(2020-01-01 5:30 +05:30)
            )),
            ("2020-01-01 00:00:00".to_string(), Some(TypeHint::Timestamp))
        );
        assert_eq!(
            encoded(&PostgresValue::TimeTimestampTz(
                datetime!(9999-12-31 23:00 -05:00)
            )),
            (
                "10000-01-01 04:00:00".to_string(),
                Some(TypeHint::Timestamp)
            )
        );
        assert_eq!(
            encoded(&PostgresValue::TimeDate(date!(0000 - 03 - 15))),
            ("0001-03-15 BC".to_string(), Some(TypeHint::Date))
        );
        assert_eq!(
            <time::Date as FromDrizzleRow<Row>>::from_row_at(&text_row("0001-03-15 BC"), 0)
                .unwrap(),
            date!(0000 - 03 - 15)
        );
        assert_eq!(
            <time::OffsetDateTime as FromDrizzleRow<Row>>::from_row_at(
                &text_row("2020-01-01 00:00:00"),
                0
            )
            .unwrap(),
            datetime!(2020-01-01 0:00 UTC)
        );
    }

    #[cfg(feature = "jiff")]
    #[test]
    fn jiff_dates_before_1_ad_send_bc_text() {
        use jiff::civil::{Date, Time, date};

        assert_eq!(
            encoded(&PostgresValue::JiffDate(date(-1, 1, 1))),
            ("0002-01-01 BC".to_string(), Some(TypeHint::Date))
        );
        assert_eq!(
            <Date as FromDrizzleRow<Row>>::from_row_at(&text_row("0002-01-01 BC"), 0).unwrap(),
            date(-1, 1, 1)
        );
        // A time of day with an offset is a `timetz`, whose offset `Time`
        // would drop.
        assert!(<Time as FromDrizzleRow<Row>>::from_row_at(&text_row("12:34:56+05"), 0).is_err());
    }

    // The Data API returns `timetz` converted to UTC with its offset
    // dropped: reading one is an error rather than a different time.
    #[cfg(feature = "chrono")]
    #[test]
    fn timetz_columns_are_not_supported() {
        let row = Row::new(
            vec![Field::StringValue("07:34:56".to_string())],
            Arc::from(vec![ColumnMetadata::builder().type_name("timetz").build()]),
        );
        let error = <chrono::NaiveTime as FromDrizzleRow<Row>>::from_row_at(&row, 0).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Type conversion error: Column type \"time with time zone\" is not supported with \
             the aws-data-api driver: Data API converts `timetz` values to UTC dropping their \
             offset and accepts no per-query result formats"
        );
    }

    #[test]
    fn arrays_decode_into_nullable_elements() {
        let row = Row::new(
            vec![
                Field::ArrayValue(ArrayValue::LongValues(vec![Some(1), None, Some(3)])),
                Field::IsNull(true),
            ],
            Arc::from(Vec::new()),
        );

        let scores = <Vec<Option<i32>> as FromDrizzleRow<Row>>::from_row_at(&row, 0).unwrap();
        assert_eq!(scores, [Some(1), None, Some(3)]);
        let missing =
            <Option<Vec<Option<String>>> as FromDrizzleRow<Row>>::from_row_at(&row, 1).unwrap();
        assert_eq!(missing, None);
        // A NULL element has no place in `Vec<i32>`.
        assert!(<Vec<i32> as FromDrizzleRow<Row>>::from_row_at(&row, 0).is_err());
        assert!(<Vec<Option<i32>> as FromDrizzleRow<Row>>::from_row_at(&row, 1).is_err());
        assert!(<Vec<Option<bool>> as FromDrizzleRow<Row>>::from_row_at(&row, 0).is_err());
    }

    #[test]
    fn encode_bytea_array_as_postgres_hex_strings() {
        let first = [0_u8, 1, 2];
        let second = [255_u8, 254];
        let value = PostgresValue::Array(vec![
            PostgresValue::Bytea(Cow::Borrowed(&first)),
            PostgresValue::Bytea(Cow::Borrowed(&second)),
        ]);

        let param = encode_param("1", &value);

        assert_eq!(param.name(), Some("1"));
        assert_eq!(param.type_hint(), None);
        assert_eq!(
            param.value(),
            Some(&Field::StringValue(
                r#"{"\\x000102","\\xfffe"}"#.to_string()
            ))
        );
    }

    // The Data API rejects `ArrayValue` parameters; arrays go as literals.
    #[test]
    fn encode_arrays_as_postgres_array_literals() {
        let encode = |value: PostgresValue<'_>| encode_param("1", &value).value().cloned();

        assert_eq!(
            encode(PostgresValue::Array(vec![
                PostgresValue::Integer(1),
                PostgresValue::Null,
                PostgresValue::Integer(-3),
            ])),
            Some(Field::StringValue("{1,NULL,-3}".to_string()))
        );
        assert_eq!(
            encode(PostgresValue::Array(vec![
                PostgresValue::Text(Cow::Borrowed(r#"a "quoted", \ value"#)),
                PostgresValue::Text(Cow::Borrowed("NULL")),
                PostgresValue::Boolean(true),
            ])),
            Some(Field::StringValue(
                r#"{"a \"quoted\", \\ value","NULL",t}"#.to_string()
            ))
        );
        assert_eq!(
            encode(PostgresValue::Array(vec![
                PostgresValue::Array(vec![PostgresValue::Bigint(1), PostgresValue::Bigint(2)]),
                PostgresValue::Array(vec![PostgresValue::Bigint(3), PostgresValue::Bigint(4)]),
            ])),
            Some(Field::StringValue("{{1,2},{3,4}}".to_string()))
        );
        assert_eq!(
            encode(PostgresValue::Array(Vec::new())),
            Some(Field::StringValue("{}".to_string()))
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn encode_json_scalars_with_data_api_type_hint() {
        let value = PostgresValue::Jsonb(serde_json::json!({ "kind": "object", "n": 1 }));

        let param = encode_param("payload", &value);

        assert_eq!(param.type_hint(), Some(&TypeHint::Json));
        match param.value().expect("encoded value") {
            Field::StringValue(value) => {
                assert_eq!(value, r#"{"kind":"object","n":1}"#);
            }
            other => panic!("expected string value, got {other:?}"),
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn encode_json_arrays_as_json_text_elements() {
        let value = PostgresValue::Array(vec![
            PostgresValue::Jsonb(serde_json::json!({ "kind": "object", "n": 1 })),
            PostgresValue::Jsonb(serde_json::json!(["array", 2])),
        ]);

        let param = encode_param("1", &value);

        assert_eq!(param.type_hint(), None);
        assert_eq!(
            param.value(),
            Some(&Field::StringValue(
                r#"{"{\"kind\":\"object\",\"n\":1}","[\"array\",2]"}"#.to_string()
            ))
        );
    }
}
