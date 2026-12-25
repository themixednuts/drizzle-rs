//! `MySQL` index options (method, online-DDL algorithm, lock) and key parts,
//! as declared with `#[MySQLIndex]` and read by migrations.

use crate::traits::{MySQLColumn, MySQLIndexColumn};
use crate::values::MySQLValue;
use drizzle_core::SQLIndexInfo;
use drizzle_core::expr::Expr;
pub use drizzle_types::mysql::ddl::{IndexAlgorithm, IndexColumn, IndexLock, IndexMethod};

/// SQL type marker accepted by a prefix-length MySQL index key part.
///
/// This trait is public only so `#[MySQLIndex]` can validate generated column
/// types in downstream crates.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not support a MySQL index prefix length",
    note = "prefix lengths are supported for character, binary, TEXT, and BLOB columns"
)]
pub trait IndexPrefixType {}

/// SQL type marker accepted by a MySQL index key part without a prefix.
///
/// This trait is public only so generated custom-column implementations can
/// preserve the same indexability checks as built-in columns.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used directly in a MySQL index",
    note = "TEXT and BLOB columns need a prefix length; JSON needs an indexed scalar expression"
)]
pub trait IndexType {}

macro_rules! impl_index_types {
    ($trait:ident: $($type:ty),+ $(,)?) => {
        $(impl $trait for $type {})+
    };
}

impl_index_types! { IndexPrefixType:
    crate::types::Char,
    crate::types::Varchar,
    crate::types::TinyText,
    crate::types::Text,
    crate::types::MediumText,
    crate::types::LongText,
    crate::types::Binary,
    crate::types::Varbinary,
    crate::types::TinyBlob,
    crate::types::Blob,
    crate::types::MediumBlob,
    crate::types::LongBlob,
}

impl_index_types! { IndexType:
    crate::types::TinyInt,
    crate::types::TinyIntUnsigned,
    crate::types::SmallInt,
    crate::types::SmallIntUnsigned,
    crate::types::MediumInt,
    crate::types::MediumIntUnsigned,
    crate::types::Int,
    crate::types::IntUnsigned,
    crate::types::BigInt,
    crate::types::BigIntUnsigned,
    crate::types::Float,
    crate::types::Double,
    crate::types::Decimal,
    crate::types::Boolean,
    crate::types::Char,
    crate::types::Varchar,
    crate::types::Binary,
    crate::types::Varbinary,
    crate::types::Date,
    crate::types::Time,
    crate::types::DateTime,
    crate::types::Timestamp,
    crate::types::Year,
    crate::types::Enum,
    crate::types::Set,
    crate::types::Bit,
}

/// The name of a column whose values an index covers whole.
#[doc(hidden)]
#[must_use]
pub const fn whole_column<C>(_column: &C) -> &'static str
where
    C: MySQLColumn<'static> + MySQLIndexColumn,
{
    C::NAME
}

/// The name of a column that an index covers a prefix of.
#[doc(hidden)]
#[must_use]
pub const fn prefix_column<C>(_column: &C) -> &'static str
where
    C: MySQLColumn<'static> + Expr<'static, MySQLValue<'static>, SQLType: IndexPrefixType>,
{
    C::NAME
}

/// `MySQL`-specific options of a generated index.
pub trait MySQLIndexInfo: SQLIndexInfo + core::fmt::Debug {
    /// The columns and expressions the index covers, in order.
    fn key_parts(&self) -> &'static [IndexColumn];
    /// The index method after `USING`, if set.
    fn method(&self) -> Option<IndexMethod>;
    /// The online-DDL algorithm, if set.
    fn algorithm(&self) -> Option<IndexAlgorithm>;
    /// The metadata-lock policy, if set.
    fn lock(&self) -> Option<IndexLock>;
}
