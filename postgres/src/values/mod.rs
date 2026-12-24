//! Values bound to and read from `PostgreSQL` queries.
//!
//! [`PostgresValue`] is a single parameter or column value.
//! [`PostgresInsertValue`] and [`PostgresUpdateValue`] are the field types of
//! the generated insert and update models.

mod conversions;
mod drivers;
mod insert;
#[cfg(feature = "serde")]
mod json;
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
pub(crate) mod temporal_text;
mod update;

pub use insert::*;
#[cfg(feature = "serde")]
pub use json::PostgresJsonType;
#[cfg(any(feature = "chrono", feature = "time", feature = "jiff"))]
#[doc(hidden)]
pub use temporal_text::FromTemporalText;
#[cfg(all(
    feature = "query",
    any(feature = "chrono", feature = "time", feature = "jiff")
))]
#[doc(hidden)]
pub use temporal_text::decode_projected_temporal;
pub use update::*;

use drizzle_core::{
    error::DrizzleError,
    sql::SQL,
    traits::{BorrowedParam, SQLParam},
};

#[cfg(feature = "uuid")]
use uuid::Uuid;

#[cfg(feature = "chrono")]
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};

#[cfg(feature = "time")]
use time::{
    Date as TimeDate, Duration as TimeDuration, OffsetDateTime, PrimitiveDateTime, Time as TimeTime,
};

#[cfg(feature = "jiff")]
use jiff::{
    Timestamp as JiffTimestamp,
    civil::{Date as JiffDate, DateTime as JiffDateTime, Time as JiffTime},
};

#[cfg(feature = "cidr")]
use cidr::{IpCidr, IpInet};

#[cfg(feature = "geo-types")]
use geo_types::{LineString, Point, Rect};

#[cfg(feature = "bit-vec")]
use bit_vec::BitVec;

#[cfg(feature = "rust-decimal")]
use rust_decimal::Decimal;

use crate::prelude::*;

use crate::traits::{FromPostgresValue, PostgresEnum};

//------------------------------------------------------------------------------
// PostgresValue Definition
//------------------------------------------------------------------------------

/// One `PostgreSQL` value, borrowed for `'a`: a bound parameter or a decoded column.
///
/// Rust values convert into it with `From` (`42_i32.into()`), and it converts
/// back with [`convert`](Self::convert) or `TryFrom`. Variants for optional
/// crates (`chrono`, `uuid`, ...) exist only with the matching feature.
///
/// # Examples
///
/// ```
/// use drizzle_postgres::values::PostgresValue;
///
/// // Integer conversion
/// let int_val: PostgresValue<'_> = 42i32.into();
/// assert!(matches!(int_val, PostgresValue::Integer(42)));
///
/// // String conversion
/// let str_val: PostgresValue<'_> = "hello".into();
/// assert!(matches!(str_val, PostgresValue::Text(_)));
///
/// // Boolean conversion
/// let bool_val: PostgresValue<'_> = true.into();
/// assert!(matches!(bool_val, PostgresValue::Boolean(true)));
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub enum PostgresValue<'a> {
    /// SMALLINT values (16-bit signed integer)
    Smallint(i16),
    /// INTEGER values (32-bit signed integer)
    Integer(i32),
    /// BIGINT values (64-bit signed integer)
    Bigint(i64),
    /// REAL values (32-bit floating point)
    Real(f32),
    /// DOUBLE PRECISION values (64-bit floating point)
    DoublePrecision(f64),
    /// NUMERIC/DECIMAL values
    #[cfg(feature = "rust-decimal")]
    Numeric(Decimal),
    /// TEXT, VARCHAR, CHAR values
    Text(Cow<'a, str>),
    /// BYTEA values (binary data)
    Bytea(Cow<'a, [u8]>),
    /// BOOLEAN values
    Boolean(bool),
    /// UUID values
    #[cfg(feature = "uuid")]
    Uuid(Uuid),
    /// JSON values (stored as text in `PostgreSQL`)
    #[cfg(feature = "serde")]
    Json(serde_json::Value),
    /// JSONB values (stored as binary in `PostgreSQL`)
    #[cfg(feature = "serde")]
    Jsonb(serde_json::Value),
    /// Native `PostgreSQL` ENUM values
    Enum(Box<dyn PostgresEnum>),

    // Date and time types
    /// DATE values
    #[cfg(feature = "chrono")]
    Date(NaiveDate),
    /// TIME values
    #[cfg(feature = "chrono")]
    Time(NaiveTime),
    /// TIMESTAMP values (without timezone)
    #[cfg(feature = "chrono")]
    Timestamp(NaiveDateTime),
    /// TIMESTAMPTZ values (with timezone)
    #[cfg(feature = "chrono")]
    TimestampTz(DateTime<FixedOffset>),
    /// INTERVAL values
    #[cfg(feature = "chrono")]
    Interval(Duration),

    // Date and time types (time crate)
    /// DATE values (time crate)
    #[cfg(feature = "time")]
    TimeDate(TimeDate),
    /// TIME values (time crate)
    #[cfg(feature = "time")]
    TimeTime(TimeTime),
    /// TIMESTAMP values without timezone (time crate)
    #[cfg(feature = "time")]
    TimeTimestamp(PrimitiveDateTime),
    /// TIMESTAMPTZ values with timezone (time crate)
    #[cfg(feature = "time")]
    TimeTimestampTz(OffsetDateTime),
    /// INTERVAL values (time crate)
    #[cfg(feature = "time")]
    TimeInterval(TimeDuration),
    /// DATE values (`jiff::civil::Date`)
    #[cfg(feature = "jiff")]
    JiffDate(JiffDate),
    /// TIME values (`jiff::civil::Time`)
    #[cfg(feature = "jiff")]
    JiffTime(JiffTime),
    /// TIMESTAMP values without timezone (`jiff::civil::DateTime`)
    #[cfg(feature = "jiff")]
    JiffDateTime(JiffDateTime),
    /// TIMESTAMPTZ values (`jiff::Timestamp`, an instant)
    #[cfg(feature = "jiff")]
    JiffTimestamp(JiffTimestamp),

    // Network address types
    /// INET values (host address with optional netmask)
    #[cfg(feature = "cidr")]
    Inet(IpInet),
    /// CIDR values (network specification)
    #[cfg(feature = "cidr")]
    Cidr(IpCidr),
    /// MACADDR values (MAC addresses)
    #[cfg(feature = "cidr")]
    MacAddr([u8; 6]),
    /// MACADDR8 values (EUI-64 MAC addresses)
    #[cfg(feature = "cidr")]
    MacAddr8([u8; 8]),

    // Geometric types (native PostgreSQL support via postgres-rs)
    /// POINT values
    #[cfg(feature = "geo-types")]
    Point(Point<f64>),
    /// PATH values (open path from `LineString`)
    #[cfg(feature = "geo-types")]
    LineString(LineString<f64>),
    /// BOX values (bounding rectangle)
    #[cfg(feature = "geo-types")]
    Rect(Rect<f64>),

    // Bit string types
    /// BIT, BIT VARYING values
    #[cfg(feature = "bit-vec")]
    BitVec(BitVec),

    // Array types (using Vec for simplicity)
    /// Array of any `PostgreSQL` type
    Array(Vec<Self>),

    /// NULL value
    #[default]
    Null,
}

impl core::fmt::Display for PostgresValue<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let value = match self {
            PostgresValue::Smallint(i) => i.to_string(),
            PostgresValue::Integer(i) => i.to_string(),
            PostgresValue::Bigint(i) => i.to_string(),
            PostgresValue::Real(r) => r.to_string(),
            PostgresValue::DoublePrecision(r) => r.to_string(),
            #[cfg(feature = "rust-decimal")]
            PostgresValue::Numeric(d) => d.to_string(),
            PostgresValue::Text(cow) => cow.to_string(),
            PostgresValue::Bytea(cow) => {
                use core::fmt::Write;
                let mut s = String::with_capacity(2 + cow.len() * 2);
                s.push_str("\\x");
                for byte in cow.iter() {
                    write!(s, "{byte:02x}").expect("writing to String cannot fail");
                }
                s
            }
            PostgresValue::Boolean(b) => b.to_string(),
            #[cfg(feature = "uuid")]
            PostgresValue::Uuid(uuid) => uuid.to_string(),
            #[cfg(feature = "serde")]
            PostgresValue::Json(json) => json.to_string(),
            #[cfg(feature = "serde")]
            PostgresValue::Jsonb(json) => json.to_string(),
            PostgresValue::Enum(enum_val) => enum_val.variant_name().to_string(),

            // Date and time types
            #[cfg(feature = "chrono")]
            PostgresValue::Date(date) => date.to_string(),
            #[cfg(feature = "chrono")]
            PostgresValue::Time(time) => time.to_string(),
            #[cfg(feature = "chrono")]
            PostgresValue::Timestamp(ts) => ts.to_string(),
            #[cfg(feature = "chrono")]
            PostgresValue::TimestampTz(ts) => ts.to_string(),
            #[cfg(feature = "chrono")]
            PostgresValue::Interval(dur) => format!("{} seconds", dur.num_seconds()),

            // Date and time types (time crate)
            #[cfg(feature = "time")]
            PostgresValue::TimeDate(date) => date.to_string(),
            #[cfg(feature = "time")]
            PostgresValue::TimeTime(time) => time.to_string(),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestamp(ts) => ts.to_string(),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestampTz(ts) => ts.to_string(),
            #[cfg(feature = "time")]
            PostgresValue::TimeInterval(dur) => format!("{} seconds", dur.whole_seconds()),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDate(date) => date.to_string(),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTime(time) => time.to_string(),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDateTime(ts) => ts.to_string(),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTimestamp(ts) => ts.to_string(),

            // Network address types
            #[cfg(feature = "cidr")]
            PostgresValue::Inet(net) => net.to_string(),
            #[cfg(feature = "cidr")]
            PostgresValue::Cidr(net) => net.to_string(),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr(mac) => format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
            ),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr8(mac) => format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], mac[6], mac[7]
            ),

            // Geometric types
            #[cfg(feature = "geo-types")]
            PostgresValue::Point(point) => format!("({},{})", point.x(), point.y()),
            #[cfg(feature = "geo-types")]
            PostgresValue::LineString(line) => {
                let coords: Vec<String> = line
                    .coords()
                    .map(|coord| format!("({},{})", coord.x, coord.y))
                    .collect();
                format!("[{}]", coords.join(","))
            }
            #[cfg(feature = "geo-types")]
            PostgresValue::Rect(rect) => {
                format!(
                    "(({},{}),({},{}))",
                    rect.min().x,
                    rect.min().y,
                    rect.max().x,
                    rect.max().y
                )
            }

            // Bit string types
            #[cfg(feature = "bit-vec")]
            PostgresValue::BitVec(bv) => bv
                .iter()
                .map(|b| if b { '1' } else { '0' })
                .collect::<String>(),

            // Array types
            PostgresValue::Array(arr) => {
                let elements: Vec<String> = arr.iter().map(ToString::to_string).collect();
                format!("{{{}}}", elements.join(","))
            }

            PostgresValue::Null => String::new(),
        };
        write!(f, "{value}")
    }
}

impl PostgresValue<'_> {
    /// Returns true if this value is NULL.
    #[inline]
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, PostgresValue::Null)
    }

    /// Returns the boolean value if this is BOOLEAN.
    #[inline]
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            PostgresValue::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the i16 value if this is SMALLINT.
    #[inline]
    #[must_use]
    pub const fn as_i16(&self) -> Option<i16> {
        match self {
            PostgresValue::Smallint(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the i32 value if this is INTEGER.
    #[inline]
    #[must_use]
    pub const fn as_i32(&self) -> Option<i32> {
        match self {
            PostgresValue::Integer(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the i64 value if this is BIGINT.
    #[inline]
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            PostgresValue::Bigint(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the f32 value if this is REAL.
    #[inline]
    #[must_use]
    pub const fn as_f32(&self) -> Option<f32> {
        match self {
            PostgresValue::Real(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the f64 value if this is DOUBLE PRECISION.
    #[inline]
    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match self {
            PostgresValue::DoublePrecision(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the decimal value if this is NUMERIC.
    #[inline]
    #[cfg(feature = "rust-decimal")]
    #[must_use]
    pub const fn as_decimal(&self) -> Option<&Decimal> {
        match self {
            PostgresValue::Numeric(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the text value if this is TEXT.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PostgresValue::Text(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    /// Returns the bytea value if this is BYTEA.
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            PostgresValue::Bytea(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    /// Returns the UUID value if this is UUID.
    #[inline]
    #[cfg(feature = "uuid")]
    #[must_use]
    pub const fn as_uuid(&self) -> Option<Uuid> {
        match self {
            PostgresValue::Uuid(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the JSON value if this is JSON.
    #[inline]
    #[cfg(feature = "serde")]
    #[must_use]
    pub const fn as_json(&self) -> Option<&serde_json::Value> {
        match self {
            PostgresValue::Json(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the JSONB value if this is JSONB.
    #[inline]
    #[cfg(feature = "serde")]
    #[must_use]
    pub const fn as_jsonb(&self) -> Option<&serde_json::Value> {
        match self {
            PostgresValue::Jsonb(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the enum value if this is a `PostgreSQL` enum.
    #[inline]
    #[must_use]
    pub fn as_enum(&self) -> Option<&dyn PostgresEnum> {
        match self {
            PostgresValue::Enum(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    /// Returns the date value if this is DATE.
    #[inline]
    #[cfg(feature = "chrono")]
    #[must_use]
    pub const fn as_date(&self) -> Option<&NaiveDate> {
        match self {
            PostgresValue::Date(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the time value if this is TIME.
    #[inline]
    #[cfg(feature = "chrono")]
    #[must_use]
    pub const fn as_time(&self) -> Option<&NaiveTime> {
        match self {
            PostgresValue::Time(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp value if this is TIMESTAMP.
    #[inline]
    #[cfg(feature = "chrono")]
    #[must_use]
    pub const fn as_timestamp(&self) -> Option<&NaiveDateTime> {
        match self {
            PostgresValue::Timestamp(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp with timezone value if this is TIMESTAMPTZ.
    #[inline]
    #[cfg(feature = "chrono")]
    #[must_use]
    pub const fn as_timestamp_tz(&self) -> Option<&DateTime<FixedOffset>> {
        match self {
            PostgresValue::TimestampTz(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the interval value if this is INTERVAL.
    #[inline]
    #[cfg(feature = "chrono")]
    #[must_use]
    pub const fn as_interval(&self) -> Option<&Duration> {
        match self {
            PostgresValue::Interval(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the inet value if this is INET.
    #[inline]
    #[cfg(feature = "cidr")]
    #[must_use]
    pub const fn as_inet(&self) -> Option<&IpInet> {
        match self {
            PostgresValue::Inet(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the cidr value if this is CIDR.
    #[inline]
    #[cfg(feature = "cidr")]
    #[must_use]
    pub const fn as_cidr(&self) -> Option<&IpCidr> {
        match self {
            PostgresValue::Cidr(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the MAC address if this is MACADDR.
    #[inline]
    #[cfg(feature = "cidr")]
    #[must_use]
    pub const fn as_macaddr(&self) -> Option<[u8; 6]> {
        match self {
            PostgresValue::MacAddr(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the MAC address if this is MACADDR8.
    #[inline]
    #[cfg(feature = "cidr")]
    #[must_use]
    pub const fn as_macaddr8(&self) -> Option<[u8; 8]> {
        match self {
            PostgresValue::MacAddr8(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the point value if this is POINT.
    #[inline]
    #[cfg(feature = "geo-types")]
    #[must_use]
    pub const fn as_point(&self) -> Option<&Point<f64>> {
        match self {
            PostgresValue::Point(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the line string value if this is PATH.
    #[inline]
    #[cfg(feature = "geo-types")]
    #[must_use]
    pub const fn as_line_string(&self) -> Option<&LineString<f64>> {
        match self {
            PostgresValue::LineString(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the rect value if this is BOX.
    #[inline]
    #[cfg(feature = "geo-types")]
    #[must_use]
    pub const fn as_rect(&self) -> Option<&Rect<f64>> {
        match self {
            PostgresValue::Rect(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the bit vector if this is BIT/VARBIT.
    #[inline]
    #[cfg(feature = "bit-vec")]
    #[must_use]
    pub const fn as_bitvec(&self) -> Option<&BitVec> {
        match self {
            PostgresValue::BitVec(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the date value if this is DATE (time crate).
    #[inline]
    #[cfg(feature = "time")]
    #[must_use]
    pub const fn as_time_date(&self) -> Option<&TimeDate> {
        match self {
            PostgresValue::TimeDate(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the time value if this is TIME (time crate).
    #[inline]
    #[cfg(feature = "time")]
    #[must_use]
    pub const fn as_time_time(&self) -> Option<&TimeTime> {
        match self {
            PostgresValue::TimeTime(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp value if this is TIMESTAMP (time crate).
    #[inline]
    #[cfg(feature = "time")]
    #[must_use]
    pub const fn as_time_timestamp(&self) -> Option<&PrimitiveDateTime> {
        match self {
            PostgresValue::TimeTimestamp(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp with timezone value if this is TIMESTAMPTZ (time crate).
    #[inline]
    #[cfg(feature = "time")]
    #[must_use]
    pub const fn as_time_timestamp_tz(&self) -> Option<&OffsetDateTime> {
        match self {
            PostgresValue::TimeTimestampTz(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the interval value if this is INTERVAL (time crate).
    #[inline]
    #[cfg(feature = "time")]
    #[must_use]
    pub const fn as_time_interval(&self) -> Option<&TimeDuration> {
        match self {
            PostgresValue::TimeInterval(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the date value if this is DATE (jiff).
    #[inline]
    #[cfg(feature = "jiff")]
    #[must_use]
    pub const fn as_jiff_date(&self) -> Option<&JiffDate> {
        match self {
            PostgresValue::JiffDate(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the time value if this is TIME (jiff).
    #[inline]
    #[cfg(feature = "jiff")]
    #[must_use]
    pub const fn as_jiff_time(&self) -> Option<&JiffTime> {
        match self {
            PostgresValue::JiffTime(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp value if this is TIMESTAMP (jiff).
    #[inline]
    #[cfg(feature = "jiff")]
    #[must_use]
    pub const fn as_jiff_datetime(&self) -> Option<&JiffDateTime> {
        match self {
            PostgresValue::JiffDateTime(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp with timezone value if this is TIMESTAMPTZ (jiff).
    #[inline]
    #[cfg(feature = "jiff")]
    #[must_use]
    pub const fn as_jiff_timestamp(&self) -> Option<&JiffTimestamp> {
        match self {
            PostgresValue::JiffTimestamp(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the array elements if this is an ARRAY.
    #[inline]
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            PostgresValue::Array(values) => Some(values),
            _ => None,
        }
    }

    /// Returns a view of this value that borrows its text and bytes.
    #[must_use]
    pub fn as_ref(&self) -> PostgresValue<'_> {
        match self {
            Self::Text(text) => PostgresValue::Text(Cow::Borrowed(text)),
            Self::Bytea(bytes) => PostgresValue::Bytea(Cow::Borrowed(bytes)),
            Self::Array(values) => {
                PostgresValue::Array(values.iter().map(PostgresValue::as_ref).collect())
            }
            other => other.clone(),
        }
    }

    /// Copies any borrowed text or bytes, so the value can outlive `'a`.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_postgres::values::PostgresValue;
    ///
    /// let kept: PostgresValue<'static> = {
    ///     let name = String::from("hello");
    ///     PostgresValue::from(name.as_str()).into_owned()
    /// };
    /// assert_eq!(kept.as_str(), Some("hello"));
    /// ```
    #[must_use]
    pub fn into_owned(self) -> PostgresValue<'static> {
        match self {
            Self::Smallint(i) => PostgresValue::Smallint(i),
            Self::Integer(i) => PostgresValue::Integer(i),
            Self::Bigint(i) => PostgresValue::Bigint(i),
            Self::Real(r) => PostgresValue::Real(r),
            Self::DoublePrecision(r) => PostgresValue::DoublePrecision(r),
            #[cfg(feature = "rust-decimal")]
            Self::Numeric(d) => PostgresValue::Numeric(d),
            Self::Text(cow) => PostgresValue::Text(Cow::Owned(cow.into_owned())),
            Self::Bytea(cow) => PostgresValue::Bytea(Cow::Owned(cow.into_owned())),
            Self::Boolean(b) => PostgresValue::Boolean(b),
            #[cfg(feature = "uuid")]
            Self::Uuid(uuid) => PostgresValue::Uuid(uuid),
            #[cfg(feature = "serde")]
            Self::Json(json) => PostgresValue::Json(json),
            #[cfg(feature = "serde")]
            Self::Jsonb(json) => PostgresValue::Jsonb(json),
            Self::Enum(enum_val) => PostgresValue::Enum(enum_val),
            Self::Null => PostgresValue::Null,
            #[cfg(feature = "chrono")]
            Self::Date(date) => PostgresValue::Date(date),
            #[cfg(feature = "chrono")]
            Self::Time(time) => PostgresValue::Time(time),
            #[cfg(feature = "chrono")]
            Self::Timestamp(ts) => PostgresValue::Timestamp(ts),
            #[cfg(feature = "chrono")]
            Self::TimestampTz(ts) => PostgresValue::TimestampTz(ts),
            #[cfg(feature = "chrono")]
            Self::Interval(dur) => PostgresValue::Interval(dur),
            #[cfg(feature = "time")]
            Self::TimeDate(v) => PostgresValue::TimeDate(v),
            #[cfg(feature = "time")]
            Self::TimeTime(v) => PostgresValue::TimeTime(v),
            #[cfg(feature = "time")]
            Self::TimeTimestamp(v) => PostgresValue::TimeTimestamp(v),
            #[cfg(feature = "time")]
            Self::TimeTimestampTz(v) => PostgresValue::TimeTimestampTz(v),
            #[cfg(feature = "time")]
            Self::TimeInterval(v) => PostgresValue::TimeInterval(v),
            #[cfg(feature = "jiff")]
            Self::JiffDate(v) => PostgresValue::JiffDate(v),
            #[cfg(feature = "jiff")]
            Self::JiffTime(v) => PostgresValue::JiffTime(v),
            #[cfg(feature = "jiff")]
            Self::JiffDateTime(v) => PostgresValue::JiffDateTime(v),
            #[cfg(feature = "jiff")]
            Self::JiffTimestamp(v) => PostgresValue::JiffTimestamp(v),
            #[cfg(feature = "cidr")]
            Self::Inet(net) => PostgresValue::Inet(net),
            #[cfg(feature = "cidr")]
            Self::Cidr(net) => PostgresValue::Cidr(net),
            #[cfg(feature = "cidr")]
            Self::MacAddr(mac) => PostgresValue::MacAddr(mac),
            #[cfg(feature = "cidr")]
            Self::MacAddr8(mac) => PostgresValue::MacAddr8(mac),
            #[cfg(feature = "geo-types")]
            Self::Point(point) => PostgresValue::Point(point),
            #[cfg(feature = "geo-types")]
            Self::LineString(line) => PostgresValue::LineString(line),
            #[cfg(feature = "geo-types")]
            Self::Rect(rect) => PostgresValue::Rect(rect),
            #[cfg(feature = "bit-vec")]
            Self::BitVec(bv) => PostgresValue::BitVec(bv),
            Self::Array(values) => {
                PostgresValue::Array(values.into_iter().map(PostgresValue::into_owned).collect())
            }
        }
    }

    /// Converts the value into a Rust type through [`FromPostgresValue`].
    ///
    /// Integers convert to other integer types when they fit, and text is
    /// parsed for numeric targets. An enum converts through its variant label
    /// and `NUMERIC` through its text form.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_postgres::values::PostgresValue;
    ///
    /// let value = PostgresValue::Integer(7);
    /// let n: i64 = value.convert().unwrap();
    /// assert_eq!(n, 7);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when `T` cannot hold the
    /// stored value, for example text that does not parse as the integer type.
    pub fn convert<T: FromPostgresValue>(self) -> Result<T, DrizzleError> {
        match self {
            PostgresValue::Boolean(value) => T::from_postgres_bool(value),
            PostgresValue::Smallint(value) => T::from_postgres_i16(value),
            PostgresValue::Integer(value) => T::from_postgres_i32(value),
            PostgresValue::Bigint(value) => T::from_postgres_i64(value),
            PostgresValue::Real(value) => T::from_postgres_f32(value),
            PostgresValue::DoublePrecision(value) => T::from_postgres_f64(value),
            #[cfg(feature = "rust-decimal")]
            PostgresValue::Numeric(value) => {
                let text = value.to_string();
                T::from_postgres_text(&text)
            }
            PostgresValue::Text(value) => T::from_postgres_text(&value),
            PostgresValue::Bytea(value) => T::from_postgres_bytes(&value),
            #[cfg(feature = "uuid")]
            PostgresValue::Uuid(value) => T::from_postgres_uuid(value),
            #[cfg(feature = "serde")]
            PostgresValue::Json(value) => T::from_postgres_json(value),
            #[cfg(feature = "serde")]
            PostgresValue::Jsonb(value) => T::from_postgres_jsonb(value),
            PostgresValue::Enum(value) => T::from_postgres_text(value.variant_name()),
            #[cfg(feature = "chrono")]
            PostgresValue::Date(value) => T::from_postgres_date(value),
            #[cfg(feature = "chrono")]
            PostgresValue::Time(value) => T::from_postgres_time(value),
            #[cfg(feature = "chrono")]
            PostgresValue::Timestamp(value) => T::from_postgres_timestamp(value),
            #[cfg(feature = "chrono")]
            PostgresValue::TimestampTz(value) => T::from_postgres_timestamptz(value),
            #[cfg(feature = "chrono")]
            PostgresValue::Interval(value) => T::from_postgres_interval(value),
            #[cfg(feature = "time")]
            PostgresValue::TimeDate(value) => T::from_postgres_time_date(value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTime(value) => T::from_postgres_time_time(value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestamp(value) => T::from_postgres_time_timestamp(value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestampTz(value) => T::from_postgres_time_timestamptz(value),
            #[cfg(feature = "time")]
            PostgresValue::TimeInterval(value) => T::from_postgres_time_interval(value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDate(value) => T::from_postgres_jiff_date(value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTime(value) => T::from_postgres_jiff_time(value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDateTime(value) => T::from_postgres_jiff_datetime(value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTimestamp(value) => T::from_postgres_jiff_timestamp(value),
            #[cfg(feature = "cidr")]
            PostgresValue::Inet(value) => T::from_postgres_inet(value),
            #[cfg(feature = "cidr")]
            PostgresValue::Cidr(value) => T::from_postgres_cidr(value),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr(value) => T::from_postgres_macaddr(value),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr8(value) => T::from_postgres_macaddr8(value),
            #[cfg(feature = "geo-types")]
            PostgresValue::Point(value) => T::from_postgres_point(value),
            #[cfg(feature = "geo-types")]
            PostgresValue::LineString(value) => T::from_postgres_linestring(value),
            #[cfg(feature = "geo-types")]
            PostgresValue::Rect(value) => T::from_postgres_rect(value),
            #[cfg(feature = "bit-vec")]
            PostgresValue::BitVec(value) => T::from_postgres_bitvec(value),
            PostgresValue::Array(value) => T::from_postgres_array(value),
            PostgresValue::Null => T::from_postgres_null(),
        }
    }

    /// Like [`convert`](Self::convert), but borrows the value (cloning data
    /// where `T` needs it).
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when `T` cannot hold the
    /// stored value.
    pub fn convert_ref<T: FromPostgresValue>(&self) -> Result<T, DrizzleError> {
        match self {
            PostgresValue::Boolean(value) => T::from_postgres_bool(*value),
            PostgresValue::Smallint(value) => T::from_postgres_i16(*value),
            PostgresValue::Integer(value) => T::from_postgres_i32(*value),
            PostgresValue::Bigint(value) => T::from_postgres_i64(*value),
            PostgresValue::Real(value) => T::from_postgres_f32(*value),
            PostgresValue::DoublePrecision(value) => T::from_postgres_f64(*value),
            #[cfg(feature = "rust-decimal")]
            PostgresValue::Numeric(value) => {
                let text = value.to_string();
                T::from_postgres_text(&text)
            }
            PostgresValue::Text(value) => T::from_postgres_text(value),
            PostgresValue::Bytea(value) => T::from_postgres_bytes(value),
            #[cfg(feature = "uuid")]
            PostgresValue::Uuid(value) => T::from_postgres_uuid(*value),
            #[cfg(feature = "serde")]
            PostgresValue::Json(value) => T::from_postgres_json(value.clone()),
            #[cfg(feature = "serde")]
            PostgresValue::Jsonb(value) => T::from_postgres_jsonb(value.clone()),
            PostgresValue::Enum(value) => T::from_postgres_text(value.variant_name()),
            #[cfg(feature = "chrono")]
            PostgresValue::Date(value) => T::from_postgres_date(*value),
            #[cfg(feature = "chrono")]
            PostgresValue::Time(value) => T::from_postgres_time(*value),
            #[cfg(feature = "chrono")]
            PostgresValue::Timestamp(value) => T::from_postgres_timestamp(*value),
            #[cfg(feature = "chrono")]
            PostgresValue::TimestampTz(value) => T::from_postgres_timestamptz(*value),
            #[cfg(feature = "chrono")]
            PostgresValue::Interval(value) => T::from_postgres_interval(*value),
            #[cfg(feature = "time")]
            PostgresValue::TimeDate(value) => T::from_postgres_time_date(*value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTime(value) => T::from_postgres_time_time(*value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestamp(value) => T::from_postgres_time_timestamp(*value),
            #[cfg(feature = "time")]
            PostgresValue::TimeTimestampTz(value) => T::from_postgres_time_timestamptz(*value),
            #[cfg(feature = "time")]
            PostgresValue::TimeInterval(value) => T::from_postgres_time_interval(*value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDate(value) => T::from_postgres_jiff_date(*value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTime(value) => T::from_postgres_jiff_time(*value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffDateTime(value) => T::from_postgres_jiff_datetime(*value),
            #[cfg(feature = "jiff")]
            PostgresValue::JiffTimestamp(value) => T::from_postgres_jiff_timestamp(*value),
            #[cfg(feature = "cidr")]
            PostgresValue::Inet(value) => T::from_postgres_inet(*value),
            #[cfg(feature = "cidr")]
            PostgresValue::Cidr(value) => T::from_postgres_cidr(*value),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr(value) => T::from_postgres_macaddr(*value),
            #[cfg(feature = "cidr")]
            PostgresValue::MacAddr8(value) => T::from_postgres_macaddr8(*value),
            #[cfg(feature = "geo-types")]
            PostgresValue::Point(value) => T::from_postgres_point(*value),
            #[cfg(feature = "geo-types")]
            PostgresValue::LineString(value) => T::from_postgres_linestring(value.clone()),
            #[cfg(feature = "geo-types")]
            PostgresValue::Rect(value) => T::from_postgres_rect(*value),
            #[cfg(feature = "bit-vec")]
            PostgresValue::BitVec(value) => T::from_postgres_bitvec(value.clone()),
            PostgresValue::Array(value) => T::from_postgres_array(value.clone()),
            PostgresValue::Null => T::from_postgres_null(),
        }
    }
}

// Implement core traits required by Drizzle
impl SQLParam for PostgresValue<'_> {
    const DIALECT: drizzle_core::dialect::Dialect = drizzle_core::dialect::Dialect::PostgreSQL;
    type DialectMarker = drizzle_core::dialect::PostgresDialect;

    /// Binds LIMIT/OFFSET values as `BIGINT` parameters so paginated queries
    /// share one SQL text (and one cached prepared statement) across pages.
    #[inline]
    fn pagination_param(value: usize) -> Option<Self> {
        i64::try_from(value).ok().map(Self::Bigint)
    }

    fn write_literal(&self, buf: &mut String) -> bool {
        let mut literal = String::new();
        let written = write_postgres_literal(self, &mut literal).is_some();
        if written {
            buf.push_str(&literal);
        }
        written
    }
}

impl BorrowedParam for PostgresValue<'_> {
    type At<'b> = PostgresValue<'b>;

    fn lend(&self) -> PostgresValue<'_> {
        self.as_ref()
    }

    fn detach<'b>(self) -> PostgresValue<'b> {
        self.into_owned()
    }
}

/// Appends a quoted string literal; `None` for text PostgreSQL cannot store.
fn write_quoted_literal(buf: &mut String, text: &str) -> Option<()> {
    if text.contains('\0') {
        return None;
    }
    buf.push('\'');
    buf.push_str(&text.replace('\'', "''"));
    buf.push('\'');
    Some(())
}

/// Appends `'text'::type`.
fn write_cast_literal(buf: &mut String, text: &str, sql_type: &str) -> Option<()> {
    write_quoted_literal(buf, text)?;
    buf.push_str("::");
    buf.push_str(sql_type);
    Some(())
}

fn float_text(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value.is_sign_positive() {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_string()
    } else {
        format!("{value:?}")
    }
}

/// Writes `value` as a PostgreSQL literal. Built-in types carry an explicit
/// cast so the literal keeps its type in any context; an enum variant is an
/// untyped string that PostgreSQL resolves against the enum it is compared
/// with, since the enum's type may live outside the `search_path`.
fn write_postgres_literal(value: &PostgresValue<'_>, buf: &mut String) -> Option<()> {
    use core::fmt::Write;
    match value {
        PostgresValue::Null => buf.push_str("NULL"),
        PostgresValue::Smallint(v) => {
            let _ = write!(buf, "{v}::smallint");
        }
        PostgresValue::Integer(v) => {
            let _ = write!(buf, "{v}::integer");
        }
        PostgresValue::Bigint(v) => {
            let _ = write!(buf, "{v}::bigint");
        }
        PostgresValue::Real(v) => write_cast_literal(buf, &float_text(f64::from(*v)), "real")?,
        PostgresValue::DoublePrecision(v) => {
            write_cast_literal(buf, &float_text(*v), "double precision")?;
        }
        #[cfg(feature = "rust-decimal")]
        PostgresValue::Numeric(v) => write_cast_literal(buf, &v.to_string(), "numeric")?,
        PostgresValue::Text(text) => write_quoted_literal(buf, text)?,
        PostgresValue::Bytea(bytes) => {
            let mut hex = String::with_capacity(2 + bytes.len() * 2);
            hex.push_str("\\x");
            for byte in bytes.iter() {
                let _ = write!(hex, "{byte:02x}");
            }
            write_cast_literal(buf, &hex, "bytea")?;
        }
        PostgresValue::Boolean(v) => buf.push_str(if *v { "TRUE" } else { "FALSE" }),
        #[cfg(feature = "uuid")]
        PostgresValue::Uuid(v) => write_cast_literal(buf, &v.to_string(), "uuid")?,
        #[cfg(feature = "serde")]
        PostgresValue::Json(v) => write_cast_literal(buf, &v.to_string(), "json")?,
        #[cfg(feature = "serde")]
        PostgresValue::Jsonb(v) => write_cast_literal(buf, &v.to_string(), "jsonb")?,
        PostgresValue::Enum(v) => write_quoted_literal(buf, v.variant_name())?,
        #[cfg(feature = "chrono")]
        PostgresValue::Date(v) => write_cast_literal(buf, &v.to_string(), "date")?,
        #[cfg(feature = "chrono")]
        PostgresValue::Time(v) => write_cast_literal(buf, &v.to_string(), "time")?,
        #[cfg(feature = "chrono")]
        PostgresValue::Timestamp(v) => write_cast_literal(buf, &v.to_string(), "timestamp")?,
        #[cfg(feature = "chrono")]
        PostgresValue::TimestampTz(v) => {
            write_cast_literal(buf, &v.to_rfc3339(), "timestamptz")?;
        }
        #[cfg(feature = "chrono")]
        PostgresValue::Interval(v) => {
            let micros = v.num_microseconds()?;
            write_cast_literal(buf, &format!("{micros} microseconds"), "interval")?;
        }
        #[cfg(feature = "time")]
        PostgresValue::TimeDate(v) => write_cast_literal(buf, &v.to_string(), "date")?,
        #[cfg(feature = "time")]
        PostgresValue::TimeTime(v) => write_cast_literal(buf, &v.to_string(), "time")?,
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestamp(v) => {
            write_cast_literal(buf, &format!("{} {}", v.date(), v.time()), "timestamp")?;
        }
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestampTz(v) => {
            let utc = v.to_offset(time::UtcOffset::UTC);
            write_cast_literal(
                buf,
                &format!("{} {}+00", utc.date(), utc.time()),
                "timestamptz",
            )?;
        }
        #[cfg(feature = "time")]
        PostgresValue::TimeInterval(v) => {
            let micros = v.whole_microseconds();
            write_cast_literal(buf, &format!("{micros} microseconds"), "interval")?;
        }
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDate(v) => write_cast_literal(buf, &v.to_string(), "date")?,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTime(v) => write_cast_literal(buf, &v.to_string(), "time")?,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDateTime(v) => write_cast_literal(buf, &v.to_string(), "timestamp")?,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTimestamp(v) => write_cast_literal(buf, &v.to_string(), "timestamptz")?,
        #[cfg(feature = "cidr")]
        PostgresValue::Inet(v) => write_cast_literal(buf, &v.to_string(), "inet")?,
        #[cfg(feature = "cidr")]
        PostgresValue::Cidr(v) => write_cast_literal(buf, &v.to_string(), "cidr")?,
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr(bytes) => {
            let text = bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(":");
            write_cast_literal(buf, &text, "macaddr")?;
        }
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr8(bytes) => {
            let text = bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(":");
            write_cast_literal(buf, &text, "macaddr8")?;
        }
        #[cfg(feature = "geo-types")]
        PostgresValue::Point(v) => {
            let text = format!("({:?},{:?})", v.x(), v.y());
            write_cast_literal(buf, &text, "point")?;
        }
        #[cfg(feature = "geo-types")]
        PostgresValue::LineString(v) => {
            let points = v
                .coords()
                .map(|coord| format!("({:?},{:?})", coord.x, coord.y))
                .collect::<Vec<_>>()
                .join(",");
            write_cast_literal(buf, &format!("[{points}]"), "path")?;
        }
        #[cfg(feature = "geo-types")]
        PostgresValue::Rect(v) => {
            let (min, max) = (v.min(), v.max());
            let text = format!("(({:?},{:?}),({:?},{:?}))", max.x, max.y, min.x, min.y);
            write_cast_literal(buf, &text, "box")?;
        }
        #[cfg(feature = "bit-vec")]
        PostgresValue::BitVec(v) => {
            buf.push_str("B'");
            for bit in v.iter() {
                buf.push(if bit { '1' } else { '0' });
            }
            buf.push('\'');
        }
        PostgresValue::Array(values) if values.is_empty() => buf.push_str("'{}'"),
        PostgresValue::Array(values) => {
            buf.push_str("ARRAY[");
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    buf.push_str(", ");
                }
                write_postgres_literal(value, buf)?;
            }
            buf.push(']');
        }
    }
    Some(())
}

impl<'a> From<PostgresValue<'a>> for SQL<'a, PostgresValue<'a>> {
    fn from(value: PostgresValue<'a>) -> Self {
        SQL::param(value)
    }
}

// Cow integration for SQL struct
impl<'a> From<PostgresValue<'a>> for Cow<'a, PostgresValue<'a>> {
    fn from(value: PostgresValue<'a>) -> Self {
        Cow::Owned(value)
    }
}

impl<'a> From<&'a PostgresValue<'a>> for Cow<'a, PostgresValue<'a>> {
    fn from(value: &'a PostgresValue<'a>) -> Self {
        Cow::Borrowed(value)
    }
}
