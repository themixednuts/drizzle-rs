use drizzle_core::dialect::ParamStyle;
use drizzle_sqlite::values::SQLiteValue;
use turso::{Connection, Row};

use super::super::prepared_common::sqlite_async_prepared_impl;
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};
use drizzle_core::error::ResultExt as _;

/// A turso connection or transaction that a prepared statement can run on.
///
/// Implemented for [`turso::Connection`] and [`turso::transaction::Transaction`], so the same
/// prepared statement runs inside or outside a transaction.
pub trait TursoExecutor {
    /// Runs `sql` with `params` and returns its rows.
    ///
    /// # Errors
    ///
    /// Returns an error when turso cannot prepare or run the statement.
    fn fetch(
        &self,
        sql: &str,
        params: Vec<turso::Value>,
    ) -> impl std::future::Future<Output = drizzle_core::error::Result<turso::Rows>>;

    /// Runs `sql` with `params` and returns the number of rows it changed.
    ///
    /// # Errors
    ///
    /// Returns an error when turso cannot prepare or run the statement.
    fn exec(
        &self,
        sql: &str,
        params: Vec<turso::Value>,
    ) -> impl std::future::Future<Output = drizzle_core::error::Result<u64>>;
}

impl TursoExecutor for Connection {
    async fn fetch(
        &self,
        sql: &str,
        params: Vec<turso::Value>,
    ) -> drizzle_core::error::Result<turso::Rows> {
        self.execute_batch("").await?;
        let mut stmt = self.prepare_cached(sql).await?;
        Ok(stmt.query(params).await?)
    }

    async fn exec(&self, sql: &str, params: Vec<turso::Value>) -> drizzle_core::error::Result<u64> {
        self.execute_batch("").await?;
        let mut stmt = self.prepare_cached(sql).await?;
        super::run::run_statement(&mut stmt, params)
            .await
            .map_err(Into::into)
    }
}

impl TursoExecutor for turso::transaction::Transaction<'_> {
    async fn fetch(
        &self,
        sql: &str,
        params: Vec<turso::Value>,
    ) -> drizzle_core::error::Result<turso::Rows> {
        let mut stmt = self.prepare_cached(sql).await?;
        Ok(stmt.query(params).await?)
    }

    async fn exec(&self, sql: &str, params: Vec<turso::Value>) -> drizzle_core::error::Result<u64> {
        let mut stmt = self.prepare_cached(sql).await?;
        super::run::run_statement(&mut stmt, params)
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
    const PARAM_STYLE: ParamStyle = ParamStyle::Named;
}

sqlite_async_prepared_impl!(TursoExecutor, Row, TursoExecutor::fetch, drop);
