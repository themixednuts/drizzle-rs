//! D1 prepared statements.
//!
//! Unlike the other SQLite drivers, D1 returns result rows as JSON objects
//! keyed by column name, so the `all`/`get` methods here require
//! `T: serde::Deserialize`. Otherwise the shape
//! mirrors the other SQLite drivers so `drizzle_prepare_impl!()` still works.

use ::worker::D1Database;
use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_sqlite::values::SQLiteValue;

use super::{bind_statement, sqlite_value_to_js};
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};

/// A query prepared for this driver: rendered once, ready to run many times
/// with new placeholder values.
///
/// Made by `.prepare()` on a query builder. It borrows the values embedded in
/// the query; [`into_owned`](SharedPreparedStatement::into_owned) copies them
/// into a `PreparedStatement<'static, ..>` that can be stored.
pub type PreparedStatement<'a, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<'a, SQLiteValue<'a>, D1Database, Marker, DecodedRow, Grouped>;

impl PreparedDriver for D1Database {
    type Cache = ();
}

impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
    /// Binds `params` and runs the statement, returning the number of rows it
    /// changed.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra),
    /// or the database error when the statement fails.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    pub async fn execute<'b, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<u64> {
        let (sql_str, bound) = self.bind(params)?;
        let context = || QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>());
        let values = bound.iter().map(sqlite_value_to_js).collect::<Vec<_>>();
        let stmt = bind_statement(conn.prepare(sql_str), &values).with_query(context)?;
        run_execute(stmt).await.with_query(context)
    }

    /// Binds `params`, runs the query, and decodes every row into `T`.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra),
    /// the database error when the query fails, or a decode error when a row
    /// does not fit `T`.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    ///
    /// # Compile-time checks
    ///
    /// The same scope and grouping checks as the query builder's `all`.
    pub async fn all<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<T>>
    where
        Marker: drizzle_core::row::CheckedQuery<Grouped, Proof>,
        T: for<'de> serde::Deserialize<'de>,
    {
        let (sql_str, bound) = self.bind(params)?;
        let context = || QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>());
        let values = bound.iter().map(sqlite_value_to_js).collect::<Vec<_>>();
        let stmt = bind_statement(conn.prepare(sql_str), &values).with_query(context)?;
        run_all::<T>(stmt).await.with_query(context)
    }

    /// Binds `params`, runs the query, and decodes its first row into `T`.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra), the
    /// database error when the query fails, or a decode error when the row does not fit `T`.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    ///
    /// # Compile-time checks
    ///
    /// The same scope and grouping checks as the query builder's `get`.
    pub async fn get<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<T>>
    where
        Marker: drizzle_core::row::CheckedQuery<Grouped, Proof>,
        T: for<'de> serde::Deserialize<'de>,
    {
        let (sql_str, bound) = self.bind(params)?;
        let context = || QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>());
        let values = bound.iter().map(sqlite_value_to_js).collect::<Vec<_>>();
        let stmt = bind_statement(conn.prepare(sql_str), &values).with_query(context)?;
        run_get::<T>(stmt).await.with_query(context)
    }
}

async fn run_execute(stmt: ::worker::D1PreparedStatement) -> drizzle_core::error::Result<u64> {
    let result = stmt
        .run()
        .await
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    if !result.success() {
        return Err(DrizzleError::Other(
            result
                .error()
                .unwrap_or_else(|| "D1 statement failed".into())
                .into(),
        ));
    }
    Ok(result
        .meta()
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?
        .and_then(|m| m.changes)
        .unwrap_or(0) as u64)
}

async fn run_all<T>(stmt: ::worker::D1PreparedStatement) -> drizzle_core::error::Result<Vec<T>>
where
    T: for<'de> serde::Deserialize<'de>,
{
    let result = stmt
        .all()
        .await
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    if !result.success() {
        return Err(DrizzleError::Other(
            result
                .error()
                .unwrap_or_else(|| "D1 query failed".into())
                .into(),
        ));
    }
    result
        .results::<T>()
        .map_err(|e| DrizzleError::Other(e.to_string().into()))
}

async fn run_get<T>(stmt: ::worker::D1PreparedStatement) -> drizzle_core::error::Result<Option<T>>
where
    T: for<'de> serde::Deserialize<'de>,
{
    stmt.first::<T>(None)
        .await
        .map_err(|e| DrizzleError::Other(e.to_string().into()))
}
