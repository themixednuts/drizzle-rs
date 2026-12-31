mod column;
mod table;
mod value;

pub use column::{MySQLColumn, MySQLIndexColumn};
#[doc(hidden)]
pub use column::{check_enum_default, same_if_declared};
pub use table::MySQLTable;
#[cfg(feature = "query")]
#[doc(hidden)]
pub use value::MySQLJsonStorage;
pub use value::{DrizzleMySQLColumn, MySQLColumnType};

use drizzle_core::error::DrizzleError;

/// An enum stored in an `ENUM(...)` column. `#[derive(MySQLEnum)]` implements it.
///
/// `MySQL` has no named enum types: the column's own type lists the variants, so
/// [`SQL_TYPE`](Self::SQL_TYPE) is the whole `ENUM(...)`.
pub trait MySQLEnum:
    Sized + Send + Sync + 'static + core::str::FromStr<Err = DrizzleError>
{
    /// The column type, such as `ENUM('low', 'high')`.
    const SQL_TYPE: &'static str;
    /// The variants' names in the database, in declaration order.
    const VARIANTS: &'static [&'static str];

    /// Returns the variant's name in the database.
    fn variant_name(&self) -> &'static str;
}
