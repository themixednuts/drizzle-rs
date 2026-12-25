//! The families of MySQL type declarations.

/// The family of a MySQL type declaration, such as `INT UNSIGNED` or
/// `VARCHAR(255)`, used when reading introspected or snapshot column types.
///
/// Integer categories keep their signedness. Arguments (length, precision,
/// scale) and `ENUM`/`SET` values are dropped. Types that are not recognized
/// are [`Custom`](Self::Custom).
///
/// # Examples
///
/// ```
/// use drizzle_types::mysql::MySQLTypeCategory;
///
/// assert_eq!(
///     MySQLTypeCategory::classify("mediumint(8) unsigned"),
///     MySQLTypeCategory::MediumIntUnsigned,
/// );
/// assert_eq!(MySQLTypeCategory::classify("DECIMAL(20, 8)"), MySQLTypeCategory::Decimal);
/// assert_eq!(MySQLTypeCategory::classify("geometry"), MySQLTypeCategory::Custom);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MySQLTypeCategory {
    TinyInt,
    TinyIntUnsigned,
    SmallInt,
    SmallIntUnsigned,
    MediumInt,
    MediumIntUnsigned,
    Int,
    IntUnsigned,
    BigInt,
    BigIntUnsigned,
    Decimal,
    Float,
    Double,
    Boolean,
    Bit,
    Char,
    Varchar,
    TinyText,
    Text,
    MediumText,
    LongText,
    Binary,
    Varbinary,
    TinyBlob,
    Blob,
    MediumBlob,
    LongBlob,
    Json,
    Date,
    Time,
    DateTime,
    Timestamp,
    Year,
    Enum,
    Set,
    Custom,
}

impl MySQLTypeCategory {
    fn starts_with_type_name(sql_type: &str, type_name: &str) -> bool {
        if sql_type.len() < type_name.len()
            || !sql_type[..type_name.len()].eq_ignore_ascii_case(type_name)
        {
            return false;
        }

        sql_type[type_name.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_')
    }

    fn is_unsigned(sql_type: &str) -> bool {
        sql_type
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .any(|word| {
                word.eq_ignore_ascii_case("unsigned") || word.eq_ignore_ascii_case("zerofill")
            })
    }

    fn integer_category(
        sql_type: &str,
        type_name: &str,
        signed: Self,
        unsigned: Self,
    ) -> Option<Self> {
        Self::starts_with_type_name(sql_type, type_name).then_some(if Self::is_unsigned(sql_type) {
            unsigned
        } else {
            signed
        })
    }

    /// Classifies a MySQL type declaration, ignoring case and arguments.
    ///
    /// `REAL` classifies as `Double`. `ZEROFILL` counts as unsigned, because
    /// MySQL adds `UNSIGNED` to a `ZEROFILL` column.
    #[must_use]
    pub fn classify(sql_type: &str) -> Self {
        let normalized = sql_type.trim();

        Self::integer_category(normalized, "tinyint", Self::TinyInt, Self::TinyIntUnsigned)
            .or_else(|| {
                Self::integer_category(
                    normalized,
                    "smallint",
                    Self::SmallInt,
                    Self::SmallIntUnsigned,
                )
            })
            .or_else(|| {
                Self::integer_category(
                    normalized,
                    "mediumint",
                    Self::MediumInt,
                    Self::MediumIntUnsigned,
                )
            })
            .or_else(|| {
                Self::integer_category(normalized, "bigint", Self::BigInt, Self::BigIntUnsigned)
            })
            .or_else(|| Self::integer_category(normalized, "integer", Self::Int, Self::IntUnsigned))
            .or_else(|| Self::integer_category(normalized, "int", Self::Int, Self::IntUnsigned))
            .unwrap_or_else(|| Self::non_integer_category(normalized))
    }

    fn non_integer_category(sql_type: &str) -> Self {
        if Self::starts_with_type_name(sql_type, "decimal")
            || Self::starts_with_type_name(sql_type, "numeric")
            || Self::starts_with_type_name(sql_type, "dec")
            || Self::starts_with_type_name(sql_type, "fixed")
        {
            Self::Decimal
        } else if Self::starts_with_type_name(sql_type, "float") {
            Self::Float
        } else if Self::starts_with_type_name(sql_type, "double")
            || Self::starts_with_type_name(sql_type, "real")
        {
            Self::Double
        } else if Self::starts_with_type_name(sql_type, "boolean")
            || Self::starts_with_type_name(sql_type, "bool")
        {
            Self::Boolean
        } else if Self::starts_with_type_name(sql_type, "bit") {
            Self::Bit
        } else if Self::starts_with_type_name(sql_type, "varchar")
            || Self::starts_with_type_name(sql_type, "character varying")
        {
            Self::Varchar
        } else if Self::starts_with_type_name(sql_type, "char")
            || Self::starts_with_type_name(sql_type, "character")
        {
            Self::Char
        } else if Self::starts_with_type_name(sql_type, "tinytext") {
            Self::TinyText
        } else if Self::starts_with_type_name(sql_type, "mediumtext") {
            Self::MediumText
        } else if Self::starts_with_type_name(sql_type, "longtext") {
            Self::LongText
        } else if Self::starts_with_type_name(sql_type, "text") {
            Self::Text
        } else if Self::starts_with_type_name(sql_type, "varbinary") {
            Self::Varbinary
        } else if Self::starts_with_type_name(sql_type, "binary") {
            Self::Binary
        } else if Self::starts_with_type_name(sql_type, "tinyblob") {
            Self::TinyBlob
        } else if Self::starts_with_type_name(sql_type, "mediumblob") {
            Self::MediumBlob
        } else if Self::starts_with_type_name(sql_type, "longblob") {
            Self::LongBlob
        } else if Self::starts_with_type_name(sql_type, "blob") {
            Self::Blob
        } else if Self::starts_with_type_name(sql_type, "json") {
            Self::Json
        } else if Self::starts_with_type_name(sql_type, "datetime") {
            Self::DateTime
        } else if Self::starts_with_type_name(sql_type, "timestamp") {
            Self::Timestamp
        } else if Self::starts_with_type_name(sql_type, "date") {
            Self::Date
        } else if Self::starts_with_type_name(sql_type, "time") {
            Self::Time
        } else if Self::starts_with_type_name(sql_type, "year") {
            Self::Year
        } else if Self::starts_with_type_name(sql_type, "enum") {
            Self::Enum
        } else if Self::starts_with_type_name(sql_type, "set") {
            Self::Set
        } else {
            Self::Custom
        }
    }

    /// Returns the name of the matching drizzle-orm (TypeScript) column
    /// builder, such as `"mysqlEnum"`. Signed and unsigned integers share a
    /// name.
    #[must_use]
    pub const fn drizzle_import(self) -> &'static str {
        match self {
            Self::TinyInt | Self::TinyIntUnsigned => "tinyint",
            Self::SmallInt | Self::SmallIntUnsigned => "smallint",
            Self::MediumInt | Self::MediumIntUnsigned => "mediumint",
            Self::Int | Self::IntUnsigned => "int",
            Self::BigInt | Self::BigIntUnsigned => "bigint",
            Self::Decimal => "decimal",
            Self::Float => "float",
            Self::Double => "double",
            Self::Boolean => "boolean",
            Self::Bit => "bit",
            Self::Char => "char",
            Self::Varchar => "varchar",
            Self::TinyText => "tinytext",
            Self::Text => "text",
            Self::MediumText => "mediumtext",
            Self::LongText => "longtext",
            Self::Binary => "binary",
            Self::Varbinary => "varbinary",
            Self::TinyBlob => "tinyblob",
            Self::Blob => "blob",
            Self::MediumBlob => "mediumblob",
            Self::LongBlob => "longblob",
            Self::Json => "json",
            Self::Date => "date",
            Self::Time => "time",
            Self::DateTime => "datetime",
            Self::Timestamp => "timestamp",
            Self::Year => "year",
            Self::Enum => "mysqlEnum",
            Self::Set => "set",
            Self::Custom => "customType",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_type_categories_parse_mysql_extensions() {
        assert_eq!(
            MySQLTypeCategory::classify("MEDIUMINT(8) UNSIGNED"),
            MySQLTypeCategory::MediumIntUnsigned
        );
        assert_eq!(
            MySQLTypeCategory::classify("INT ZEROFILL"),
            MySQLTypeCategory::IntUnsigned
        );
        assert_eq!(
            MySQLTypeCategory::classify("DECIMAL(20, 8)"),
            MySQLTypeCategory::Decimal
        );
        assert_eq!(
            MySQLTypeCategory::classify("ENUM('draft', 'published')"),
            MySQLTypeCategory::Enum
        );
        assert_eq!(
            MySQLTypeCategory::classify("DATETIME(6)"),
            MySQLTypeCategory::DateTime
        );
    }

    #[test]
    fn type_names_do_not_match_longer_identifiers() {
        assert_eq!(
            MySQLTypeCategory::classify("introspection_type"),
            MySQLTypeCategory::Custom
        );
    }
}
