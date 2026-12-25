//! `PostgreSQL` column type definitions
//!
//! Defines the core `PostgreSQL` data types for schema definition.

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
    /// `PostgreSQL` INTEGER type - 32-bit signed integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-INT>
    Integer,

    /// `PostgreSQL` BIGINT type - 64-bit signed integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-INT>
    Bigint,

    /// `PostgreSQL` SMALLINT type - 16-bit signed integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-INT>
    Smallint,

    /// `PostgreSQL` SERIAL type - auto-incrementing 32-bit integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-SERIAL>
    Serial,

    /// `PostgreSQL` SMALLSERIAL type - auto-incrementing 16-bit integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-SERIAL>
    Smallserial,

    /// `PostgreSQL` BIGSERIAL type - auto-incrementing 64-bit integer
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-SERIAL>
    Bigserial,

    /// `PostgreSQL` TEXT type - variable-length character string
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-character.html>
    #[default]
    Text,

    /// `PostgreSQL` VARCHAR type - variable-length character string with limit
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-character.html>
    Varchar,

    /// `PostgreSQL` CHAR type - fixed-length character string
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-character.html>
    Char,

    /// `PostgreSQL` REAL type - single precision floating-point number
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-FLOAT>
    Real,

    /// `PostgreSQL` DOUBLE PRECISION type - double precision floating-point number
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-FLOAT>
    DoublePrecision,

    /// `PostgreSQL` NUMERIC type - exact numeric with selectable precision
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-numeric.html#DATATYPE-NUMERIC-DECIMAL>
    Numeric,

    /// `PostgreSQL` BOOLEAN type - true/false
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-boolean.html>
    Boolean,

    /// `PostgreSQL` BYTEA type - binary data
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-binary.html>
    Bytea,

    /// `PostgreSQL` UUID type - universally unique identifier
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-uuid.html>
    Uuid,

    /// `PostgreSQL` JSON type - JSON data
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-json.html>
    Json,

    /// `PostgreSQL` JSONB type - binary JSON data
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-json.html>
    Jsonb,

    /// `PostgreSQL` TIMESTAMP type - date and time
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Timestamp,

    /// `PostgreSQL` TIMESTAMPTZ type - date and time with time zone
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Timestamptz,

    /// `PostgreSQL` DATE type - calendar date
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Date,

    /// `PostgreSQL` TIME type - time of day
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Time,

    /// `PostgreSQL` TIMETZ type - time of day with time zone
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Timetz,

    /// `PostgreSQL` INTERVAL type - time interval
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-datetime.html>
    Interval,

    /// `PostgreSQL` INET type - IPv4 or IPv6 host address
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-net-types.html>
    Inet,

    /// `PostgreSQL` CIDR type - IPv4 or IPv6 network address
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-net-types.html>
    Cidr,

    /// `PostgreSQL` MACADDR type - MAC address
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-net-types.html>
    MacAddr,

    /// `PostgreSQL` MACADDR8 type - EUI-64 MAC address
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-net-types.html>
    MacAddr8,

    /// `PostgreSQL` POINT type - geometric point
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Point,

    /// `PostgreSQL` LINE type - geometric line (infinite)
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Line,

    /// `PostgreSQL` LSEG type - geometric line segment
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Lseg,

    /// `PostgreSQL` BOX type - geometric box
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Box,

    /// `PostgreSQL` PATH type - geometric path
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Path,

    /// `PostgreSQL` POLYGON type - geometric polygon
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Polygon,

    /// `PostgreSQL` CIRCLE type - geometric circle
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-geometric.html>
    Circle,

    /// `PostgreSQL` BIT type - fixed-length bit string
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-bit.html>
    Bit,

    /// `PostgreSQL` BIT VARYING type - variable-length bit string
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-bit.html>
    Varbit,

    /// `PostgreSQL` custom ENUM type - user-defined enumerated type
    ///
    /// See: <https://www.postgresql.org/docs/current/datatype-enum.html>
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
            Self::Enum(name) => name.as_str(), // Custom enum type name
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
