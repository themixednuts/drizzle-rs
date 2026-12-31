//! `PostgreSQL` column types ([`PostgreSQLType`]).

use crate::alloc_prelude::String;

/// A `PostgreSQL` column type as written in DDL.
///
/// See <https://www.postgresql.org/docs/current/datatype.html>.
///
/// # Examples
///
/// ```
/// use drizzle_types::postgres::PostgreSQLType;
///
/// let int_type = PostgreSQLType::Integer;
/// assert_eq!(int_type.to_sql_type(), "INTEGER");
///
/// let serial = PostgreSQLType::Serial;
/// assert!(serial.is_serial());
/// ```
#[derive(Default, Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PostgreSQLType {
    /// `INTEGER`: 32-bit signed integer
    Integer,

    /// `BIGINT`: 64-bit signed integer
    Bigint,

    /// `SMALLINT`: 16-bit signed integer
    Smallint,

    /// `SERIAL`: auto-incrementing 32-bit integer
    Serial,

    /// `SMALLSERIAL`: auto-incrementing 16-bit integer
    Smallserial,

    /// `BIGSERIAL`: auto-incrementing 64-bit integer
    Bigserial,

    /// `TEXT`: variable-length character string
    #[default]
    Text,

    /// `VARCHAR`: variable-length character string with a limit
    Varchar,

    /// `CHAR`: fixed-length character string
    Char,

    /// `REAL`: single precision floating-point number
    Real,

    /// `DOUBLE PRECISION`: double precision floating-point number
    DoublePrecision,

    /// `NUMERIC`: exact numeric with selectable precision
    Numeric,

    /// `BOOLEAN`: true/false
    Boolean,

    /// `BYTEA`: binary data
    Bytea,

    /// `UUID`: universally unique identifier
    Uuid,

    /// `JSON`: JSON data
    Json,

    /// `JSONB`: binary JSON data
    Jsonb,

    /// `TIMESTAMP`: date and time
    Timestamp,

    /// `TIMESTAMPTZ`: date and time with time zone
    Timestamptz,

    /// `DATE`: calendar date
    Date,

    /// `TIME`: time of day
    Time,

    /// `TIMETZ`: time of day with time zone
    Timetz,

    /// `INTERVAL`: time interval
    Interval,

    /// `INET`: IPv4 or IPv6 host address
    Inet,

    /// `CIDR`: IPv4 or IPv6 network address
    Cidr,

    /// `MACADDR`: MAC address
    MacAddr,

    /// `MACADDR8`: EUI-64 MAC address
    MacAddr8,

    /// `POINT`: geometric point
    Point,

    /// `LINE`: geometric line (infinite)
    Line,

    /// `LSEG`: geometric line segment
    Lseg,

    /// `BOX`: geometric box
    Box,

    /// `PATH`: geometric path
    Path,

    /// `POLYGON`: geometric polygon
    Polygon,

    /// `CIRCLE`: geometric circle
    Circle,

    /// `BIT`: fixed-length bit string
    Bit,

    /// `BIT VARYING`: variable-length bit string
    Varbit,

    /// A user-defined enum type (`CREATE TYPE ... AS ENUM`), by name
    Enum(String),
}

impl PostgreSQLType {
    /// Creates a native enum column type with the given type name.
    #[must_use]
    pub fn from_enum_attribute(enum_name: &str) -> Self {
        Self::Enum(String::from(enum_name))
    }

    /// Returns the type as written in DDL, such as `"DOUBLE PRECISION"`.
    ///
    /// For a native enum this is the enum's type name.
    #[must_use]
    pub const fn to_sql_type(&self) -> &str {
        match self {
            Self::Integer => "INTEGER",
            Self::Bigint => "BIGINT",
            Self::Smallint => "SMALLINT",
            Self::Smallserial => "SMALLSERIAL",
            Self::Serial => "SERIAL",
            Self::Bigserial => "BIGSERIAL",
            Self::Text => "TEXT",
            Self::Varchar => "VARCHAR",
            Self::Char => "CHAR",
            Self::Real => "REAL",
            Self::DoublePrecision => "DOUBLE PRECISION",
            Self::Numeric => "NUMERIC",
            Self::Boolean => "BOOLEAN",
            Self::Bytea => "BYTEA",
            Self::Uuid => "UUID",
            Self::Json => "JSON",
            Self::Jsonb => "JSONB",
            Self::Timestamp => "TIMESTAMP",
            Self::Timestamptz => "TIMESTAMPTZ",
            Self::Date => "DATE",
            Self::Time => "TIME",
            Self::Timetz => "TIMETZ",
            Self::Interval => "INTERVAL",
            Self::Inet => "INET",
            Self::Cidr => "CIDR",
            Self::MacAddr => "MACADDR",
            Self::MacAddr8 => "MACADDR8",
            Self::Point => "POINT",
            Self::Line => "LINE",
            Self::Lseg => "LSEG",
            Self::Box => "BOX",
            Self::Path => "PATH",
            Self::Polygon => "POLYGON",
            Self::Circle => "CIRCLE",
            Self::Bit => "BIT",
            Self::Varbit => "VARBIT",
            Self::Enum(name) => name.as_str(),
        }
    }

    /// Returns `true` for the auto-incrementing types: `SMALLSERIAL`, `SERIAL`, `BIGSERIAL`.
    #[must_use]
    pub const fn is_serial(&self) -> bool {
        matches!(self, Self::Smallserial | Self::Serial | Self::Bigserial)
    }
}

impl core::fmt::Display for PostgreSQLType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.to_sql_type())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_sql_type() {
        assert_eq!(PostgreSQLType::Integer.to_sql_type(), "INTEGER");
        assert_eq!(PostgreSQLType::Smallserial.to_sql_type(), "SMALLSERIAL");
        assert_eq!(PostgreSQLType::Bigint.to_sql_type(), "BIGINT");
        assert_eq!(PostgreSQLType::Text.to_sql_type(), "TEXT");
        assert_eq!(
            PostgreSQLType::DoublePrecision.to_sql_type(),
            "DOUBLE PRECISION"
        );
        assert_eq!(PostgreSQLType::Boolean.to_sql_type(), "BOOLEAN");
    }

    #[test]
    fn test_is_serial() {
        assert!(PostgreSQLType::Smallserial.is_serial());
        assert!(PostgreSQLType::Serial.is_serial());
        assert!(PostgreSQLType::Bigserial.is_serial());
        assert!(!PostgreSQLType::Integer.is_serial());
        assert!(!PostgreSQLType::Text.is_serial());
    }
}
