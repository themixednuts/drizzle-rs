//! The type `PostgreSQL` gives each [`PostgresValue`].

use super::PostgresValue;

// Both drivers re-export the types of the `postgres-types` crate.
#[cfg(feature = "postgres-sync")]
pub use postgres::types::{Kind, ToSql, Type};
#[cfg(not(feature = "postgres-sync"))]
pub use tokio_postgres::types::{Kind, ToSql, Type};

/// The type whose binary format the driver writes for the value. `None` for
/// what the server has to infer: a `NULL`, an enum label and an array.
#[must_use]
pub const fn type_of(value: &PostgresValue<'_>) -> Option<Type> {
    Some(match value {
        PostgresValue::Smallint(_) => Type::INT2,
        PostgresValue::Integer(_) => Type::INT4,
        PostgresValue::Bigint(_) => Type::INT8,
        PostgresValue::Real(_) => Type::FLOAT4,
        PostgresValue::DoublePrecision(_) => Type::FLOAT8,
        #[cfg(feature = "rust-decimal")]
        PostgresValue::Numeric(_) => Type::NUMERIC,
        PostgresValue::Text(_) => Type::TEXT,
        PostgresValue::Bytea(_) => Type::BYTEA,
        PostgresValue::Boolean(_) => Type::BOOL,
        #[cfg(feature = "uuid")]
        PostgresValue::Uuid(_) => Type::UUID,
        #[cfg(feature = "serde")]
        PostgresValue::Json(_) => Type::JSON,
        #[cfg(feature = "serde")]
        PostgresValue::Jsonb(_) => Type::JSONB,
        #[cfg(feature = "chrono")]
        PostgresValue::Date(_) => Type::DATE,
        #[cfg(feature = "chrono")]
        PostgresValue::Time(_) => Type::TIME,
        #[cfg(feature = "chrono")]
        PostgresValue::Timestamp(_) => Type::TIMESTAMP,
        #[cfg(feature = "chrono")]
        PostgresValue::TimestampTz(_) => Type::TIMESTAMPTZ,
        #[cfg(feature = "chrono")]
        PostgresValue::Interval(_) => Type::INTERVAL,
        #[cfg(feature = "cidr")]
        PostgresValue::Inet(_) => Type::INET,
        #[cfg(feature = "cidr")]
        PostgresValue::Cidr(_) => Type::CIDR,
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr(_) => Type::MACADDR,
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr8(_) => Type::MACADDR8,
        #[cfg(feature = "geo-types")]
        PostgresValue::Point(_) => Type::POINT,
        #[cfg(feature = "geo-types")]
        PostgresValue::LineString(_) => Type::PATH,
        #[cfg(feature = "geo-types")]
        PostgresValue::Rect(_) => Type::BOX,
        #[cfg(feature = "bit-vec")]
        PostgresValue::BitVec(_) => Type::VARBIT,
        #[cfg(feature = "time")]
        PostgresValue::TimeDate(_) => Type::DATE,
        #[cfg(feature = "time")]
        PostgresValue::TimeTime(_) => Type::TIME,
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestamp(_) => Type::TIMESTAMP,
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestampTz(_) => Type::TIMESTAMPTZ,
        #[cfg(feature = "time")]
        PostgresValue::TimeInterval(_) => Type::INTERVAL,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDate(_) => Type::DATE,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTime(_) => Type::TIME,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDateTime(_) => Type::TIMESTAMP,
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTimestamp(_) => Type::TIMESTAMPTZ,
        PostgresValue::Null | PostgresValue::Enum(_) | PostgresValue::Array(_) => return None,
    })
}

/// The type of an array of such elements, if [`type_of`] returns the type for
/// a value other than text.
#[must_use]
pub fn array_type_of(element: &Type) -> Option<Type> {
    Some(match *element {
        Type::INT2 => Type::INT2_ARRAY,
        Type::INT4 => Type::INT4_ARRAY,
        Type::INT8 => Type::INT8_ARRAY,
        Type::FLOAT4 => Type::FLOAT4_ARRAY,
        Type::FLOAT8 => Type::FLOAT8_ARRAY,
        Type::NUMERIC => Type::NUMERIC_ARRAY,
        Type::BYTEA => Type::BYTEA_ARRAY,
        Type::BOOL => Type::BOOL_ARRAY,
        Type::UUID => Type::UUID_ARRAY,
        Type::JSON => Type::JSON_ARRAY,
        Type::JSONB => Type::JSONB_ARRAY,
        Type::DATE => Type::DATE_ARRAY,
        Type::TIME => Type::TIME_ARRAY,
        Type::TIMESTAMP => Type::TIMESTAMP_ARRAY,
        Type::TIMESTAMPTZ => Type::TIMESTAMPTZ_ARRAY,
        Type::INTERVAL => Type::INTERVAL_ARRAY,
        Type::INET => Type::INET_ARRAY,
        Type::CIDR => Type::CIDR_ARRAY,
        Type::MACADDR => Type::MACADDR_ARRAY,
        Type::MACADDR8 => Type::MACADDR8_ARRAY,
        Type::POINT => Type::POINT_ARRAY,
        Type::PATH => Type::PATH_ARRAY,
        Type::BOX => Type::BOX_ARRAY,
        Type::VARBIT => Type::VARBIT_ARRAY,
        _ => return None,
    })
}
