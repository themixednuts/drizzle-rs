use drizzle_core::{SQLSchemaType, SQLViewInfo, TableRef};
use drizzle_types::mysql::ddl::{ViewAlgorithm, ViewCheckOption, ViewSqlSecurity};

use crate::index::MySQLIndexInfo;

/// `MySQL`-specific options of a generated view.
pub trait MySQLViewInfo: SQLViewInfo + core::fmt::Debug {
    /// The `ALGORITHM` option, if set.
    fn algorithm(&self) -> Option<ViewAlgorithm>;
    /// The `SQL SECURITY` option, if set.
    fn sql_security(&self) -> Option<ViewSqlSecurity>;
    /// The `WITH .. CHECK OPTION` mode, if set.
    fn check_option(&self) -> Option<ViewCheckOption>;
}

/// The `MySQL` dialect marker for schema items.
///
/// Used as a type parameter (`SQLTable<'a, MySQLSchemaType, MySQLValue<'a>>`)
/// to tie tables, indexes and views to `MySQL`. The variants name the kinds
/// of schema object.
#[derive(Debug, Clone)]
pub enum MySQLSchemaType {
    /// A table definition.
    Table(&'static TableRef),
    /// An index definition.
    Index(&'static dyn MySQLIndexInfo),
    /// A view definition.
    View(&'static dyn MySQLViewInfo),
}

impl SQLSchemaType for MySQLSchemaType {}
