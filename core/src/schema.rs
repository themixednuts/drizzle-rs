//! Schema metadata for database enums.

#[allow(unused_imports)]
use crate::prelude::*;
use core::any::Any;

/// Schema metadata for a database enum type, such as a PostgreSQL
/// `CREATE TYPE ... AS ENUM`.
///
/// Implemented by `#[derive(PostgresEnum)]`.
pub trait SQLEnumInfo: Any + Send + Sync {
    /// The schema the type is created in, if it is not the default one.
    fn schema(&self) -> Option<&'static str>;

    /// The type name in the database.
    fn name(&self) -> &'static str;

    /// The `CREATE TYPE` statement for this enum.
    fn create_type_sql(&self) -> String;

    /// Every value of the enum, in declaration order.
    fn variants(&self) -> &'static [&'static str];
}

impl core::fmt::Debug for dyn SQLEnumInfo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SQLEnumInfo")
            .field("name", &self.name())
            .field("variants", &self.variants())
            .finish()
    }
}
