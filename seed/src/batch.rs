//! The most bind parameters each database accepts in one statement. Larger inserts
//! are split into several.

/// Maximum parameter count for `SQLite` (`SQLITE_MAX_VARIABLE_NUMBER` default).
#[cfg(feature = "sqlite")]
pub const SQLITE_MAX_PARAMS: usize = 32766;

/// Maximum parameter count for `PostgreSQL`.
#[cfg(feature = "postgres")]
pub const POSTGRES_MAX_PARAMS: usize = 65535;

/// Maximum marker count in one `MySQL` prepared statement.
#[cfg(feature = "mysql")]
pub const MYSQL_MAX_PARAMS: usize = 65535;
