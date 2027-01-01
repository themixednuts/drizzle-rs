use drizzle_core::dialect::ParamStyle;
use drizzle_sqlite::values::SQLiteValue;
use libsql::{Connection, Row};

use super::super::prepared_common::sqlite_async_prepared_impl;
use super::{
    Drizzle,
    run::{Runner, Running, Statements, run_statement},
};
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};
use crate::transaction::sqlite::libsql::Transaction;
use drizzle_core::error::{Result, ResultExt as _};

/// What a prepared statement can run on: the database handle, a transaction,
/// or libsql's own [`Connection`] or [`Transaction`](libsql::Transaction).
///
/// The handle and drizzle's transaction keep the statement that a prepared
/// statement compiled for its next run. libsql's own types have no place for
/// it, so there SQLite parses the query on every run.
pub trait LibSQLExecutor {
    /// Runs `sql` with `params` and returns its rows.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement.
    fn fetch(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> impl std::future::Future<Output = Result<libsql::Rows>>;

    /// Runs `sql` with `params` and returns the number of rows it changed.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement.
    fn exec(
        &self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> impl std::future::Future<Output = Result<u64>>;

    /// The connection with its compiled statements, if this keeps them.
    #[doc(hidden)]
    fn statements(&self) -> Result<Option<Statements<'_>>> {
        Ok(None)
    }
}

impl LibSQLExecutor for Connection {
    async fn fetch(&self, sql: &str, params: Vec<libsql::Value>) -> Result<libsql::Rows> {
        Ok(self.query(sql, params).await?)
    }

    async fn exec(&self, sql: &str, params: Vec<libsql::Value>) -> Result<u64> {
        let statement = self.prepare(sql).await?;
        Ok(run_statement(&statement, params).await?)
    }
}

impl LibSQLExecutor for libsql::Transaction {
    async fn fetch(&self, sql: &str, params: Vec<libsql::Value>) -> Result<libsql::Rows> {
        Connection::fetch(self, sql, params).await
    }

    async fn exec(&self, sql: &str, params: Vec<libsql::Value>) -> Result<u64> {
        Connection::exec(self, sql, params).await
    }
}

macro_rules! runner_executor {
    ($($runner:ty),+) => {$(
        impl<Schema> LibSQLExecutor for $runner {
            async fn fetch(&self, sql: &str, params: Vec<libsql::Value>) -> Result<libsql::Rows> {
                Runner::statements(self)?.conn.fetch(sql, params).await
            }

            async fn exec(&self, sql: &str, params: Vec<libsql::Value>) -> Result<u64> {
                Ok(Runner::statements(self)?.execute(sql, params).await?)
            }

            fn statements(&self) -> Result<Option<Statements<'_>>> {
                Runner::statements(self).map(Some)
            }
        }
    )+};
}
runner_executor!(Drizzle<Schema>, Transaction<Schema>);

/// Starts a query, with a statement the executor kept if it has one.
pub(super) async fn query<'c>(
    executor: &'c impl LibSQLExecutor,
    sql: &str,
    params: Vec<libsql::Value>,
) -> Result<Running<'c>> {
    match executor.statements()? {
        Some(statements) => Ok(statements.query(sql, params).await?),
        None => Ok(Running::uncached(executor.fetch(sql, params).await?)),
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
    const PARAM_STYLE: ParamStyle = super::run::PARAM_STYLE;
}

sqlite_async_prepared_impl!(LibSQLExecutor, Row, query, Running::finish);
