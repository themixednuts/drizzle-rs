//! The families of `SQLite` type declarations.

/// The affinity group of a `SQLite` type declaration, such as `VARCHAR(255)`
/// or `INTEGER`.
///
/// Only the type names listed on each variant are recognized, exactly or
/// followed directly by `(`; anything else is `Numeric`. This is simpler
/// than `SQLite`'s own substring rules, so `BIGINT UNSIGNED` is `Numeric`
/// here.
///
/// # Examples
///
/// ```
/// use drizzle_types::sqlite::SQLTypeCategory;
///
/// assert_eq!(SQLTypeCategory::from_sql_type("INTEGER"), SQLTypeCategory::Integer);
/// assert_eq!(SQLTypeCategory::from_sql_type("VARCHAR(255)"), SQLTypeCategory::Text);
/// assert_eq!(SQLTypeCategory::from_sql_type("REAL"), SQLTypeCategory::Real);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum SQLTypeCategory {
    /// INT, INTEGER, TINYINT, SMALLINT, MEDIUMINT, BIGINT, UNSIGNED BIG INT,
    /// INT2, INT8
    Integer,
    /// REAL, DOUBLE, DOUBLE PRECISION, FLOAT
    Real,
    /// NUMERIC, DECIMAL, BOOLEAN, DATE, DATETIME, and any unrecognized type
    Numeric,
    /// TEXT, CHARACTER, VARCHAR, VARYING CHARACTER, NCHAR, NATIVE CHARACTER,
    /// NVARCHAR, CLOB
    Text,
    /// BLOB
    Blob,
}

const INT_AFFINITIES: &[&str] = &[
    "int",
    "integer",
    "tinyint",
    "smallint",
    "mediumint",
    "bigint",
    "unsigned big int",
    "int2",
    "int8",
];

const REAL_AFFINITIES: &[&str] = &["real", "double", "double precision", "float"];

const NUMERIC_AFFINITIES: &[&str] = &["numeric", "decimal", "boolean", "date", "datetime"];

const TEXT_AFFINITIES: &[&str] = &[
    "text",
    "character",
    "varchar",
    "varying character",
    "nchar",
    "native character",
    "nvarchar",
    "clob",
];

impl SQLTypeCategory {
    /// Classifies a SQL type declaration, ignoring case.
    #[must_use]
    pub fn from_sql_type(sql_type: &str) -> Self {
        fn starts_with_paren(s: &str, prefix: &str) -> bool {
            if s.len() <= prefix.len() {
                return false;
            }
            s[..prefix.len()].eq_ignore_ascii_case(prefix) && s.as_bytes()[prefix.len()] == b'('
        }

        for a in INT_AFFINITIES {
            if sql_type.eq_ignore_ascii_case(a) || starts_with_paren(sql_type, a) {
                return Self::Integer;
            }
        }

        for a in REAL_AFFINITIES {
            if sql_type.eq_ignore_ascii_case(a) || starts_with_paren(sql_type, a) {
                return Self::Real;
            }
        }

        for a in NUMERIC_AFFINITIES {
            if sql_type.eq_ignore_ascii_case(a) || starts_with_paren(sql_type, a) {
                return Self::Numeric;
            }
        }

        for a in TEXT_AFFINITIES {
            if sql_type.eq_ignore_ascii_case(a) || starts_with_paren(sql_type, a) {
                return Self::Text;
            }
        }

        if sql_type.eq_ignore_ascii_case("blob") || starts_with_paren(sql_type, "blob") {
            return Self::Blob;
        }

        Self::Numeric
    }

    /// Returns the name of the matching drizzle-orm (TypeScript) column
    /// builder, such as `"integer"`.
    #[must_use]
    pub const fn drizzle_import(&self) -> &'static str {
        match self {
            Self::Integer => "integer",
            Self::Real => "real",
            Self::Numeric => "numeric",
            Self::Text => "text",
            Self::Blob => "blob",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sql_type_category() {
        assert_eq!(
            SQLTypeCategory::from_sql_type("INTEGER"),
            SQLTypeCategory::Integer
        );
        assert_eq!(
            SQLTypeCategory::from_sql_type("varchar(255)"),
            SQLTypeCategory::Text
        );
        assert_eq!(
            SQLTypeCategory::from_sql_type("REAL"),
            SQLTypeCategory::Real
        );
        assert_eq!(
            SQLTypeCategory::from_sql_type("BLOB"),
            SQLTypeCategory::Blob
        );
        assert_eq!(
            SQLTypeCategory::from_sql_type("DECIMAL(10,2)"),
            SQLTypeCategory::Numeric
        );
    }
}
