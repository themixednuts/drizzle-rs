//! Prepared statements for the Durable Objects SQL driver.
//!
//! Rows come back as column-keyed objects, so `all`/`get` require
//! `T: serde::Deserialize`.

use ::worker::{SqlStorage, SqlStorageValue};
use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_sqlite::values::SQLiteValue;

use super::{DurableStorage, sqlite_value_to_storage};
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};

/// A query prepared for this driver: rendered once, ready to run many times
/// with new placeholder values.
///
/// Made by `.prepare()` on a query builder. It borrows the values embedded in
/// the query; [`into_owned`](SharedPreparedStatement::into_owned) copies them
/// into a `PreparedStatement<'static, ..>` that can be stored.
pub type PreparedStatement<'a, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<'a, SQLiteValue<'a>, DurableStorage, Marker, DecodedRow, Grouped>;

impl PreparedDriver for DurableStorage {
    type Cache = ();
}

impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
    /// Binds `params` and runs the statement, returning the cursor's
    /// `rows_written` count.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra),
    /// or the database error when the statement fails.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    pub fn execute<'b, const N: usize>(
        &'b self,
        conn: &DurableStorage,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<u64> {
        let (sql_str, bound) = self.bind(params)?;
        let values = bound.iter().map(sqlite_value_to_storage).collect();
        run_execute(conn.sql(), sql_str, values)
            .with_query(|| QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>()))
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
    pub fn all<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &DurableStorage,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<T>>
    where
        Marker: drizzle_core::row::CheckedQuery<Grouped, Proof>,
        T: for<'de> serde::Deserialize<'de>,
    {
        let (sql_str, bound) = self.bind(params)?;
        let values = bound.iter().map(sqlite_value_to_storage).collect();
        run_all::<T>(conn.sql(), sql_str, values)
            .with_query(|| QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>()))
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
    pub fn get<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &DurableStorage,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<T>>
    where
        Marker: drizzle_core::row::CheckedQuery<Grouped, Proof>,
        T: for<'de> serde::Deserialize<'de>,
    {
        let (sql_str, bound) = self.bind(params)?;
        let values = bound.iter().map(sqlite_value_to_storage).collect();
        run_get::<T>(conn.sql(), sql_str, values)
            .with_query(|| QueryContext::new(sql_str, &bound.iter().collect::<Vec<_>>()))
    }
}

fn run_execute(
    conn: &SqlStorage,
    sql: &str,
    values: Vec<SqlStorageValue>,
) -> drizzle_core::error::Result<u64> {
    let cursor = conn
        .exec(sql, Some(values))
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    // Drain so `rows_written` is populated.
    let _ = cursor
        .to_array::<serde::de::IgnoredAny>()
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    Ok(cursor.rows_written() as u64)
}

fn run_all<T>(
    conn: &SqlStorage,
    sql: &str,
    values: Vec<SqlStorageValue>,
) -> drizzle_core::error::Result<Vec<T>>
where
    T: for<'de> serde::Deserialize<'de>,
{
    let cursor = conn
        .exec(sql, Some(values))
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    cursor
        .to_array::<T>()
        .map_err(|e| DrizzleError::Other(e.to_string().into()))
}

fn run_get<T>(
    conn: &SqlStorage,
    sql: &str,
    values: Vec<SqlStorageValue>,
) -> drizzle_core::error::Result<Option<T>>
where
    T: for<'de> serde::Deserialize<'de>,
{
    let cursor = conn
        .exec(sql, Some(values))
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    let rows = cursor
        .to_array::<T>()
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
    Ok(rows.into_iter().next())
}
