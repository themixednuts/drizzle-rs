use drizzle_sqlite::values::SQLiteValue;
use libsql::{Connection, Row};

use super::super::prepared_common::sqlite_async_prepared_impl;
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};
use drizzle_core::error::ResultExt as _;

/// A libsql connection or transaction that a prepared statement can run on.
///
/// Implemented for [`libsql::Connection`] and [`libsql::Transaction`], so the same
/// prepared statement runs inside or outside a transaction.
pub trait LibsqlExecutor {
    /// Runs `sql` with `params` and returns its rows.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement.
    fn fetch(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> impl std::future::Future<Output = drizzle_core::error::Result<libsql::Rows>>;

    /// Runs `sql` with `params` and returns the number of rows it changed.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement.
    fn exec(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> impl std::future::Future<Output = drizzle_core::error::Result<u64>>;
}

impl LibsqlExecutor for Connection {
    async fn fetch(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> drizzle_core::error::Result<libsql::Rows> {
        Ok(self.query(sql, params).await?)
    }

    async fn exec(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> drizzle_core::error::Result<u64> {
        let statement = self.prepare(sql).await?;
        super::run::run_statement(&statement, params)
            .await
            .map_err(Into::into)
    }
}

impl LibsqlExecutor for libsql::Transaction {
    async fn fetch(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> drizzle_core::error::Result<libsql::Rows> {
        Ok(self.query(sql, params).await?)
    }

    async fn exec(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> drizzle_core::error::Result<u64> {
        let statement = self.prepare(sql).await?;
        super::run::run_statement(&statement, params)
            .await
            .map_err(Into::into)
    }
}

/// A query prepared for this driver: rendered once, ready to run many times
/// with new placeholder values.
///
/// Made by `.prepare()` on a query builder. It borrows the values embedded in
/// the query; [`into_owned`](SharedPreparedStatement::into_owned) copies them
/// into a `PreparedStatement<'static, ..>` that can be stored.
pub type PreparedStatement<'a, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<'a, SQLiteValue<'a>, Connection, Marker, DecodedRow, Grouped>;

impl PreparedDriver for Connection {
    type Cache = ();
}

sqlite_async_prepared_impl!(LibsqlExecutor, Row, libsql::Value);
