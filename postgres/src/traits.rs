//! Traits for `PostgreSQL` tables, columns, enums and custom column types,
//! and for decoding values and driver rows.
//!
//! The macros implement most of these: `#[PostgresTable]` implements
//! [`PostgresTable`] and [`PostgresColumn`], and `#[derive(PostgresEnum)]`
//! implements [`DrizzlePostgresColumn`] (and [`PostgresEnum`] for native enums).
//! Implement [`FromPostgresValue`] yourself to decode a custom type.

mod column;
mod table;
mod value;

#[cfg(not(feature = "std"))]
use crate::prelude::*;
pub use column::*;
use core::any::Any;
use drizzle_core::error::DrizzleError;
pub use table::*;
pub use value::*;

use crate::values::PostgresValue;

/// Object-safe view of a Rust enum stored as a `PostgreSQL` enum value.
///
/// `#[derive(PostgresEnum)]` implements it for enums stored as a native
/// `PostgreSQL` enum type; integer-backed (`#[repr(...)]`) enums do not get it.
/// It lets a [`PostgresValue`] hold any enum value as `dyn PostgresEnum` and
/// bind it with its type name.
#[allow(clippy::wrong_self_convention)]
pub trait PostgresEnum: Send + Sync + Any {
    /// Returns the `PostgreSQL` enum type name, such as `"mood"`.
    fn enum_type_name(&self) -> &'static str;

    /// Returns `self` as a trait object.
    fn as_enum(&self) -> &dyn PostgresEnum;

    /// Returns the variant's SQL label, such as `"happy"`.
    fn variant_name(&self) -> &'static str;

    /// Clones this value into a boxed trait object.
    fn into_boxed(&self) -> Box<dyn PostgresEnum>;

    /// Parses a variant from its SQL label.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when `value` is not a valid
    /// variant name for this enum.
    fn try_from_str(value: &str) -> Result<Self, DrizzleError>
    where
        Self: Sized;
}

impl core::fmt::Debug for &dyn PostgresEnum {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PostgresSQLEnum")
            .field("type", &self.enum_type_name())
            .field("variant", &self.variant_name())
            .finish()
    }
}

impl PartialEq for &dyn PostgresEnum {
    fn eq(&self, other: &Self) -> bool {
        self.enum_type_name() == other.enum_type_name()
            && self.variant_name() == other.variant_name()
    }
}

impl core::fmt::Debug for Box<dyn PostgresEnum> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PostgresSQLEnum")
            .field("type", &self.enum_type_name())
            .field("variant", &self.variant_name())
            .finish()
    }
}

impl Clone for Box<dyn PostgresEnum> {
    fn clone(&self) -> Self {
        self.into_boxed()
    }
}

impl PartialEq for Box<dyn PostgresEnum> {
    fn eq(&self, other: &Self) -> bool {
        self.enum_type_name() == other.enum_type_name()
            && self.variant_name() == other.variant_name()
    }
}

/// A custom Rust type that can be used as a `PostgreSQL` column type.
///
/// `#[derive(PostgresEnum)]` implements it. Implement it to use a type of your
/// own as a field of a `#[PostgresTable]`.
///
/// The associated items say how the column is declared (`SQLType`,
/// `SQL_TYPE`, `NEEDS_CREATE_TYPE`, `SCHEMA`) and how values are read
/// (`decode`, and `decode_json` in relational queries) and written
/// (`encode`). `decode` exists with a driver feature and `decode_json` with
/// the `query` feature.
///
/// Table models and `#[derive(PostgresFromRow)]` structs read the type with
/// `decode`. For a query to return it by itself or in a tuple, the type also
/// has to be a row of one column:
///
/// ```
/// # #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))] {
/// # use drizzle_postgres::{traits::DrizzlePostgresColumn, values::PostgresValue};
/// use drizzle_core::{Cons, FromDrizzleRow, Nil, NullProbeRow, RowColumnList};
/// use drizzle_core::error::DrizzleError;
/// use drizzle_postgres::Row;
///
/// struct Cents(i64);
/// # impl DrizzlePostgresColumn for Cents {
/// #     type SQLType = drizzle_postgres::types::Int8;
/// #     const SQL_TYPE: &'static str = "bigint";
/// #     fn decode(row: &Row, idx: usize) -> Result<Self, DrizzleError> {
/// #         row.try_get(idx).map(Self).map_err(|e| DrizzleError::ConversionError(e.to_string().into()))
/// #     }
/// #     #[cfg(feature = "query")]
/// #     fn decode_json(value: &serde_json::Value) -> Result<Self, DrizzleError> {
/// #         value.as_i64().map(Self).ok_or_else(|| DrizzleError::ConversionError("not an integer".into()))
/// #     }
/// #     fn encode(&self) -> PostgresValue<'_> { PostgresValue::Bigint(self.0) }
/// # }
///
/// impl FromDrizzleRow<Row> for Cents {
///     const COLUMN_COUNT: usize = 1;
///
///     fn from_row_at(row: &Row, offset: usize) -> Result<Self, DrizzleError> {
///         Self::decode(row, offset)
///     }
/// }
///
/// impl RowColumnList<Row> for Cents {
///     type Columns = Cons<Self, Nil>;
/// }
///
/// // `Option<Cents>`
/// impl NullProbeRow<Row> for Cents {
///     fn is_null_at(row: &Row, offset: usize) -> Result<bool, DrizzleError> {
///         Ok(<Option<i64>>::from_row_at(row, offset)?.is_none())
///     }
/// }
/// # }
/// ```
///
/// Implementing it also gives `From<T> for PostgresValue`, which goes through
/// [`encode_owned`](Self::encode_owned).
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as a PostgreSQL column type",
    note = "add #[derive(PostgresEnum)] for enum types, or use a supported primitive type"
)]
pub trait DrizzlePostgresColumn: Sized {
    /// The SQL type marker of the column.
    ///
    /// Use one of the built-in PostgreSQL markers, such as `Text`, `Int4`,
    /// `Bytea`, `Boolean`, `Numeric`, `Enum`, or `Any`.
    type SQLType: drizzle_core::types::DataType;

    /// The column type written into the DDL: `"text"`, `"integer"`, or
    /// the native enum type's name.
    const SQL_TYPE: &'static str;

    /// [`SQL_TYPE`](Self::SQL_TYPE) as `CREATE TABLE` writes it. Native
    /// enums quote and schema-qualify their type (`"app"."Mood"`); other
    /// types use `SQL_TYPE` unchanged.
    const DDL_TYPE: &'static str = Self::SQL_TYPE;

    /// Whether the type is an SQL expression by itself, as the enums are that
    /// drizzle's derive macros handle.
    #[doc(hidden)]
    const IS_EXPRESSION: bool = false;

    /// Whether the type needs a `CREATE TYPE`, as native enums do.
    const NEEDS_CREATE_TYPE: bool = false;

    /// The schema of a type that needs `CREATE TYPE`, such as a native enum with
    /// `#[postgres_enum(schema = "...")]`.
    const SCHEMA: &'static str = "public";

    /// Reads a value from column `idx` of a driver row.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the column at `idx`
    /// cannot be decoded into this type.
    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    fn decode(row: &crate::Row, idx: usize) -> Result<Self, DrizzleError>;

    /// Decodes a value from the JSON that the relational query API reads
    /// (`query` feature).
    ///
    /// PostgreSQL's `json_build_object` writes the column: integers and
    /// booleans as such, `json` columns unchanged, and other types as their
    /// text. `numeric`, `real` and `double precision` are text too, because a
    /// JSON number would lose digits. `drizzle::core::query::decode_postgres_bytea`
    /// reads the text of a `bytea` column.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the JSON is no value of
    /// this type.
    #[cfg(feature = "query")]
    fn decode_json(value: &serde_json::Value) -> Result<Self, DrizzleError>;

    /// Converts the value to a borrowed [`PostgresValue`] for binding.
    fn encode(&self) -> PostgresValue<'_>;

    /// Encodes the value as an owned bind parameter.
    ///
    /// The default calls [`encode`](Self::encode) and copies the result.
    /// Override it when the type can move its buffer into the value instead.
    fn encode_owned(self) -> PostgresValue<'static> {
        self.encode().into_owned()
    }
}

impl<'a, T> From<T> for PostgresValue<'a>
where
    T: DrizzlePostgresColumn,
{
    fn from(value: T) -> Self {
        value.encode_owned()
    }
}

/// How relational queries write a column of a [`DrizzlePostgresColumn`] type
/// whose `SQL_TYPE` is `sql_type`.
#[cfg(feature = "query")]
#[doc(hidden)]
#[must_use]
pub const fn json_projection(sql_type: &str) -> drizzle_core::query::JsonProjectionKind {
    use drizzle_core::query::JsonProjectionKind;

    const fn starts_with(text: &[u8], prefix: &[u8]) -> bool {
        let mut index = 0;
        while index < prefix.len() {
            if index == text.len() || !text[index].eq_ignore_ascii_case(&prefix[index]) {
                return false;
            }
            index += 1;
        }
        true
    }

    const INEXACT: [&[u8]; 5] = [b"numeric", b"decimal", b"real", b"double", b"float"];
    let text = sql_type.as_bytes();
    let mut index = 0;
    while index < INEXACT.len() {
        if starts_with(text, INEXACT[index]) {
            return match text {
                [.., b']'] => JsonProjectionKind::TextArray,
                _ => JsonProjectionKind::Text,
            };
        }
        index += 1;
    }
    JsonProjectionKind::Native
}
