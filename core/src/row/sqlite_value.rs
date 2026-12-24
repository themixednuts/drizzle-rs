//! Shared `FromDrizzleRow` machinery for SQLite-flavored driver rows.
//!
//! `rusqlite::Row`, `libsql::Row`, `turso::Row` and `drizzle-sqlite`'s
//! `SQLiteRow` each fetch a cell as a tagged union of integer, real, text,
//! blob or null. Each implements [`SQLiteValueRow`] to turn its cell into a [`SQLiteCell`];
//! the leaf [`FromDrizzleRow`] impls for every Rust target type (`i64`,
//! `f64`, `String`, `Vec<u8>`, `bool`, `uuid::Uuid`, chrono and serde
//! types, `Option<T>`) are blanket impls here, keyed on
//! `R: SQLiteValueRow`.
//!
//! ## NULL probes
//!
//! `Option<T>::from_row_at` only needs to know whether a cell is NULL — it
//! shouldn't pay the cost of materialising a large `Text`/`Blob` value into
//! an owned [`SQLiteCell`] just to throw it away. The trait therefore
//! exposes a dedicated [`SQLiteValueRow::is_null_at`] method with a
//! `cell_at`-based default impl. Drivers that can probe NULL without
//! allocating (e.g. `rusqlite::Row::get_ref`) override it.

use crate::conv::{checked_float_to_int, parse_bool_text, parse_number_text};
use crate::error::DrizzleError;
use crate::prelude::{String, ToString, Vec, format};
use crate::row::FromDrizzleRow;

/// SQLite-flavored cell value. The union of the four storage classes plus NULL,
/// matching what `libsql::Value` and `turso::Value` already expose.
#[derive(Debug, Clone)]
pub enum SQLiteCell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl SQLiteCell {
    #[inline]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

/// Implemented by SQLite-flavored row types whose cells live in a tagged
/// union (`rusqlite::ValueRef`, `libsql::Value`, `turso::Value`). Drivers
/// normalize one cell into a [`SQLiteCell`]; the shared blanket impls below
/// take care of every target type.
pub trait SQLiteValueRow {
    /// Fetch the column at `offset` and normalize it into a [`SQLiteCell`].
    /// Errors should reflect driver-side I/O / range failures — `Ok(Null)`
    /// is the standard "NULL was here" outcome, not an error.
    fn cell_at(&self, offset: usize) -> Result<SQLiteCell, DrizzleError>;

    /// Return `true` if the column at `offset` is NULL.
    ///
    /// The default implementation materialises the cell and inspects its
    /// tag. Drivers that can probe NULL without allocating (e.g.
    /// `rusqlite::Row::get_ref`) should override this — the `Option<T>`
    /// blanket calls `is_null_at` on every fetch, so avoiding the
    /// materialisation matters for large `Text` / `Blob` columns.
    #[inline]
    fn is_null_at(&self, offset: usize) -> Result<bool, DrizzleError> {
        Ok(self.cell_at(offset)?.is_null())
    }
}

// =============================================================================
// Integer types
// =============================================================================

/// Produce the IEEE 754 `f64` representation of an `i64`, matching `i as f64`
/// semantics without using a precision-losing `as` cast.
///
/// Splits `i` into a sign-extended high `i32` half and an unsigned low `u32`
/// half, both converted via the exact [`From`] trait, then recombines with a
/// `2^32` multiply. The result is identical to `i as f64` for all `i64`
/// inputs (inexact beyond `|i| > 2^53` in the same way the direct cast is).
#[inline]
fn i64_to_f64(i: i64) -> f64 {
    let high = i32::try_from(i >> 32).expect("sign-extended high word fits in i32");
    let low = u32::try_from(i & 0xFFFF_FFFF).expect("masked low word fits in u32");
    f64::from(high) * 4_294_967_296.0_f64 + f64::from(low)
}

/// Decodes an integer cell the way `drizzle-sqlite`'s `FromSQLiteValue` does,
/// so a builder select reads what a table model reads: an INTEGER through
/// `from_integer`, TEXT holding an integer, or an integral REAL in range
/// (SQLite's NUMERIC affinity and columns declared TEXT or REAL store either).
fn integer_from_cell<T>(
    cell: SQLiteCell,
    type_name: &str,
    from_integer: impl FnOnce(i64) -> Result<T, DrizzleError>,
) -> Result<T, DrizzleError>
where
    T: core::str::FromStr + TryFrom<i128>,
    <T as core::str::FromStr>::Err: core::fmt::Display,
    <T as TryFrom<i128>>::Error: core::fmt::Display,
{
    match cell {
        SQLiteCell::Integer(i) => from_integer(i),
        SQLiteCell::Text(s) => parse_number_text(&s, type_name),
        SQLiteCell::Real(r) => checked_float_to_int(r, type_name),
        SQLiteCell::Null => Err(DrizzleError::ConversionError(
            "unexpected NULL for integer".into(),
        )),
        SQLiteCell::Blob(_) => Err(DrizzleError::ConversionError(
            format!("cannot convert BLOB to {type_name}").into(),
        )),
    }
}

macro_rules! sqlite_value_int_impl {
    ($($ty:ty),*) => { $(
        impl<R: SQLiteValueRow> FromDrizzleRow<R> for $ty {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
                integer_from_cell(row.cell_at(offset)?, stringify!($ty), |i| {
                    i.try_into().map_err(|e: core::num::TryFromIntError| {
                        DrizzleError::ConversionError(e.to_string().into())
                    })
                })
            }
        }
    )* }
}

sqlite_value_int_impl!(i8, i16, i32, isize, u8, u16, u32);

// `u64`/`usize` are stored with their bits reinterpreted as `i64` (drizzle's
// `From<u64> for SQLiteValue`), so a negative INTEGER is a value above
// `i64::MAX` and decodes back to it.
fn unsigned_from_stored_bits<T>(stored: i64) -> Result<T, DrizzleError>
where
    T: TryFrom<u64>,
    T::Error: core::fmt::Display,
{
    T::try_from(stored.cast_unsigned())
        .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))
}

macro_rules! sqlite_value_unsigned64_impl {
    ($($ty:ty),*) => { $(
        impl<R: SQLiteValueRow> FromDrizzleRow<R> for $ty {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
                integer_from_cell(row.cell_at(offset)?, stringify!($ty), unsigned_from_stored_bits)
            }
        }
    )* }
}

sqlite_value_unsigned64_impl!(u64, usize);

impl<R: SQLiteValueRow> FromDrizzleRow<R> for i64 {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        integer_from_cell(row.cell_at(offset)?, "i64", Ok)
    }
}

// =============================================================================
// Float types
// =============================================================================

impl<R: SQLiteValueRow> FromDrizzleRow<R> for f64 {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        match row.cell_at(offset)? {
            SQLiteCell::Real(r) => Ok(r),
            // SQLite's NUMERIC affinity allows an integer to come back from a
            // column declared REAL; preserve the existing libsql behavior of
            // accepting that and round-tripping via the exact `i64_to_f64`
            // helper. (turso used a decimal-string parse for the same idea —
            // this is the more correct path.)
            SQLiteCell::Integer(i) => Ok(i64_to_f64(i)),
            SQLiteCell::Null => Err(DrizzleError::ConversionError(
                "unexpected NULL for float".into(),
            )),
            _ => Err(DrizzleError::ConversionError("expected real value".into())),
        }
    }
}

impl<R: SQLiteValueRow> FromDrizzleRow<R> for f32 {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let v = f64::from_row_at(row, offset)?;
        // Decimal-string round-trip matches IEEE-754 round-to-nearest
        // semantics and avoids the lossy `as` cast.
        let f: Self = format!("{v}")
            .parse()
            .map_err(|e: core::num::ParseFloatError| {
                DrizzleError::ConversionError(e.to_string().into())
            })?;
        if v.is_finite() && !f.is_finite() {
            return Err(DrizzleError::ConversionError(
                format!("f64 value {v} overflows f32").into(),
            ));
        }
        Ok(f)
    }
}

// =============================================================================
// Bool, String, Vec<u8>
// =============================================================================

impl<R: SQLiteValueRow> FromDrizzleRow<R> for bool {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        // As `drizzle-sqlite`'s `FromSQLiteValue` decodes a bool.
        match row.cell_at(offset)? {
            SQLiteCell::Integer(i) => Ok(i != 0),
            SQLiteCell::Real(r) => Ok(r != 0.0),
            SQLiteCell::Text(s) => parse_bool_text(&s),
            SQLiteCell::Null => Err(DrizzleError::ConversionError(
                "unexpected NULL for bool".into(),
            )),
            SQLiteCell::Blob(_) => Err(DrizzleError::ConversionError(
                "cannot convert BLOB to bool".into(),
            )),
        }
    }
}

impl<R: SQLiteValueRow> FromDrizzleRow<R> for String {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        match row.cell_at(offset)? {
            SQLiteCell::Text(s) => Ok(s),
            SQLiteCell::Null => Err(DrizzleError::ConversionError(
                "unexpected NULL for string".into(),
            )),
            _ => Err(DrizzleError::ConversionError("expected text value".into())),
        }
    }
}

impl<R: SQLiteValueRow> FromDrizzleRow<R> for Vec<u8> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        match row.cell_at(offset)? {
            SQLiteCell::Blob(b) => Ok(b),
            SQLiteCell::Null => Err(DrizzleError::ConversionError(
                "unexpected NULL for blob".into(),
            )),
            _ => Err(DrizzleError::ConversionError("expected blob value".into())),
        }
    }
}

// =============================================================================
// Option<T>: NULL-aware wrapper
// =============================================================================

/// A multi-column `T` (a select model in a LEFT JOIN) is absent only when
/// every one of its columns is NULL: a matched row may hold NULL in any
/// nullable column, the first included.
impl<R: SQLiteValueRow, T> FromDrizzleRow<R> for Option<T>
where
    T: FromDrizzleRow<R>,
{
    const COLUMN_COUNT: usize = T::COLUMN_COUNT;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        for column in offset..offset + T::COLUMN_COUNT.max(1) {
            if !row.is_null_at(column)? {
                return T::from_row_at(row, offset).map(Some);
            }
        }
        Ok(None)
    }
}

// =============================================================================
// Feature-gated types
// =============================================================================

#[cfg(feature = "uuid")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for uuid::Uuid {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        match row.cell_at(offset)? {
            SQLiteCell::Text(s) => Self::parse_str(&s).map_err(Into::into),
            SQLiteCell::Blob(b) => Self::from_slice(&b)
                .map_err(|e| DrizzleError::ConversionError(e.to_string().into())),
            _ => Err(DrizzleError::ConversionError(
                "expected TEXT or BLOB for UUID".into(),
            )),
        }
    }
}

#[cfg(feature = "chrono")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for chrono::NaiveDate {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        s.parse()
            .map_err(|e: chrono::ParseError| DrizzleError::ConversionError(e.to_string().into()))
    }
}

#[cfg(feature = "chrono")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for chrono::NaiveTime {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        s.parse()
            .map_err(|e: chrono::ParseError| DrizzleError::ConversionError(e.to_string().into()))
    }
}

#[cfg(feature = "chrono")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for chrono::NaiveDateTime {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        chrono_text::naive(&s).map_err(chrono_parse_error)
    }
}

#[cfg(feature = "chrono")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for chrono::DateTime<chrono::Utc> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        // Text without an offset, as the SQLite conversion and SQLite's own
        // `CURRENT_TIMESTAMP` write, is UTC.
        chrono_text::utc(&s).map_err(chrono_parse_error)
    }
}

/// Parsers for the text chrono values are stored as.
///
/// The SQLite conversions write a space between date and time, as SQLite's own
/// date and time functions do, and chrono's `FromStr` reads only ISO 8601's
/// `T`, which versions before 0.6.0 wrote for a `DateTime`. Each parser accepts
/// both, and reads a date and time without an offset as UTC.
#[cfg(feature = "chrono")]
mod chrono_text {
    use chrono::{DateTime, NaiveDateTime, ParseResult, Utc};

    /// SQLite's `YYYY-MM-DD HH:MM:SS[.fraction]`, or ISO 8601.
    pub(crate) fn naive(text: &str) -> ParseResult<NaiveDateTime> {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").or_else(|_| text.parse())
    }

    /// A date and time with an offset, or without one, which is UTC.
    pub(crate) fn utc(text: &str) -> ParseResult<DateTime<Utc>> {
        text.parse().or_else(|error| {
            naive(text)
                .map(|value| DateTime::from_naive_utc_and_offset(value, Utc))
                .map_err(|_| error)
        })
    }
}

#[cfg(feature = "chrono")]
fn chrono_parse_error(error: chrono::ParseError) -> DrizzleError {
    DrizzleError::ConversionError(error.to_string().into())
}

/// Parsers for the text `time` values are stored as.
///
/// Each accepts what the SQLite conversions write and the forms SQLite's own
/// date and time functions produce (`HH:MM:SS`, a space between date and time,
/// no offset for UTC).
#[cfg(feature = "time")]
mod time_text {
    use time::format_description::well_known::{Iso8601, Rfc3339};
    use time::macros::format_description;

    /// `HH:MM:SS[.fraction]`. Versions before 0.2.0 wrote ISO 8601's `T`
    /// prefix, which is accepted too.
    pub(crate) fn time(text: &str) -> Result<time::Time, time::error::Parse> {
        let text = text.strip_prefix('T').unwrap_or(text);
        time::Time::parse(
            text,
            format_description!("[hour]:[minute]:[second].[subsecond]"),
        )
        .or_else(|_| time::Time::parse(text, format_description!("[hour]:[minute]:[second]")))
    }

    /// ISO 8601, or SQLite's `YYYY-MM-DD HH:MM:SS[.fraction]`.
    pub(crate) fn primitive(text: &str) -> Result<time::PrimitiveDateTime, time::error::Parse> {
        time::PrimitiveDateTime::parse(text, &Iso8601::DATE_TIME)
            .or_else(|_| {
                time::PrimitiveDateTime::parse(
                    text,
                    format_description!(
                        "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond]"
                    ),
                )
            })
            .or_else(|_| {
                time::PrimitiveDateTime::parse(
                    text,
                    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
                )
            })
    }

    /// RFC 3339, or a date and time without an offset, which is UTC.
    pub(crate) fn offset(text: &str) -> Result<time::OffsetDateTime, time::error::Parse> {
        time::OffsetDateTime::parse(text, &Rfc3339).or_else(|error| {
            primitive(text)
                .map(time::PrimitiveDateTime::assume_utc)
                .map_err(|_| error)
        })
    }
}

#[cfg(feature = "time")]
fn time_parse_error(error: time::error::Parse) -> DrizzleError {
    DrizzleError::ConversionError(error.to_string().into())
}

#[cfg(feature = "time")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for time::Date {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        Self::parse(&s, &time::format_description::well_known::Iso8601::DATE)
            .map_err(time_parse_error)
    }
}

#[cfg(feature = "time")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for time::Time {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        time_text::time(&s).map_err(time_parse_error)
    }
}

#[cfg(feature = "time")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for time::PrimitiveDateTime {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        time_text::primitive(&s).map_err(time_parse_error)
    }
}

#[cfg(feature = "time")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for time::OffsetDateTime {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        time_text::offset(&s).map_err(time_parse_error)
    }
}

/// Parses SQLite text as a jiff value.
#[cfg(feature = "jiff")]
fn parse_jiff<T: core::str::FromStr<Err = jiff::Error>>(text: &str) -> Result<T, DrizzleError> {
    text.parse()
        .map_err(|e: jiff::Error| DrizzleError::ConversionError(e.to_string().into()))
}

#[cfg(feature = "jiff")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for jiff::civil::Date {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        parse_jiff(&String::from_row_at(row, offset)?)
    }
}

#[cfg(feature = "jiff")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for jiff::civil::Time {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        parse_jiff(&String::from_row_at(row, offset)?)
    }
}

#[cfg(feature = "jiff")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for jiff::civil::DateTime {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        parse_jiff(&String::from_row_at(row, offset)?)
    }
}

#[cfg(feature = "jiff")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for jiff::Timestamp {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        // RFC 3339 as the SQLite conversion writes it; text without an offset
        // (as SQLite's own `CURRENT_TIMESTAMP` writes) is UTC.
        s.parse().or_else(|_| {
            let civil: jiff::civil::DateTime = parse_jiff(&s)?;
            jiff::tz::Offset::UTC
                .to_timestamp(civil)
                .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))
        })
    }
}

/// A JSON column read on its own (`select(t.meta)`) decodes through
/// [`Json`](crate::json::Json), so the payload type needs no impls.
#[cfg(feature = "serde")]
impl<R: SQLiteValueRow, T: serde::de::DeserializeOwned> FromDrizzleRow<R> for crate::json::Json<T> {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        match row.cell_at(offset)? {
            SQLiteCell::Text(text) => Self::from_json_str(&text),
            SQLiteCell::Blob(bytes) => Self::from_json_slice(&bytes),
            SQLiteCell::Integer(value) => Self::from_json_value(serde_json::Value::from(value)),
            SQLiteCell::Real(value) => Self::from_json_value(
                serde_json::Number::from_f64(value)
                    .map(serde_json::Value::Number)
                    .ok_or_else(|| {
                        DrizzleError::ConversionError(
                            "cannot convert a non-finite REAL to JSON".into(),
                        )
                    })?,
            ),
            SQLiteCell::Null => Err(DrizzleError::ConversionError(
                "unexpected NULL for a JSON column".into(),
            )),
        }
    }
}

#[cfg(feature = "serde")]
impl<R: SQLiteValueRow> FromDrizzleRow<R> for serde_json::Value {
    const COLUMN_COUNT: usize = 1;
    fn from_row_at(row: &R, offset: usize) -> Result<Self, DrizzleError> {
        let s = String::from_row_at(row, offset)?;
        serde_json::from_str(&s).map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::{SQLiteCell, SQLiteValueRow};
    use crate::error::DrizzleError;
    use crate::row::FromDrizzleRow;

    struct IntegerCell(i64);

    impl SQLiteValueRow for IntegerCell {
        fn cell_at(&self, _offset: usize) -> Result<SQLiteCell, DrizzleError> {
            Ok(SQLiteCell::Integer(self.0))
        }
    }

    // drizzle writes `u64::MAX` as INTEGER -1 (bits reinterpreted).
    #[test]
    fn unsigned_64_bit_values_decode_stored_bits() {
        assert_eq!(u64::from_row_at(&IntegerCell(-1), 0).unwrap(), u64::MAX);
        assert_eq!(
            u64::from_row_at(&IntegerCell(i64::MIN), 0).unwrap(),
            i64::MAX.cast_unsigned() + 1
        );
        assert_eq!(usize::from_row_at(&IntegerCell(7), 0).unwrap(), 7);
        assert!(u32::from_row_at(&IntegerCell(-1), 0).is_err());
    }

    struct Cell(SQLiteCell);

    impl SQLiteValueRow for Cell {
        fn cell_at(&self, _offset: usize) -> Result<SQLiteCell, DrizzleError> {
            Ok(self.0.clone())
        }
    }

    fn text(value: &str) -> Cell {
        Cell(SQLiteCell::Text(value.into()))
    }

    fn real(value: f64) -> Cell {
        Cell(SQLiteCell::Real(value))
    }

    // Integer TEXT and integral REAL in range decode, as `FromSQLiteValue`
    // decodes them for a table model.
    #[test]
    fn integers_decode_from_text_and_real() {
        assert_eq!(i64::from_row_at(&text("-42"), 0).unwrap(), -42);
        assert_eq!(i64::from_row_at(&real(42.0), 0).unwrap(), 42);
        assert_eq!(i32::from_row_at(&text("7"), 0).unwrap(), 7);
        assert_eq!(
            u64::from_row_at(&text("18446744073709551615"), 0).unwrap(),
            u64::MAX
        );
        assert_eq!(u64::from_row_at(&real(7.0), 0).unwrap(), 7);

        assert!(i64::from_row_at(&real(1.5), 0).is_err());
        assert!(i64::from_row_at(&text("4.2"), 0).is_err());
        assert!(i32::from_row_at(&text("3000000000"), 0).is_err());
        assert!(u8::from_row_at(&real(256.0), 0).is_err());
        assert!(u64::from_row_at(&text("-1"), 0).is_err());
        assert!(i64::from_row_at(&Cell(SQLiteCell::Blob(vec![1])), 0).is_err());
    }

    #[test]
    fn bools_decode_from_text_and_real() {
        for (value, expected) in [("1", true), ("YES", true), ("on", true), ("False", false)] {
            assert_eq!(bool::from_row_at(&text(value), 0).unwrap(), expected);
        }
        assert!(bool::from_row_at(&real(1.0), 0).unwrap());
        assert!(!bool::from_row_at(&real(0.0), 0).unwrap());
        assert!(bool::from_row_at(&text("maybe"), 0).is_err());
    }
}
