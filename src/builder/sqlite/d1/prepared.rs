//! D1 prepared statements.

use ::worker::D1Database;
use drizzle_sqlite::row::SQLiteRow;
use drizzle_sqlite::values::SQLiteValue;

use super::{fetch, run};
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};
use crate::builder::sqlite::js::decode_selected;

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
        let (sql, bound) = self.bind(params)?;
        let params: Vec<_> = bound.iter().collect();
        run(conn, sql, &params).await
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
    /// The same checks as the query builder's `all`.
    pub async fn all<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<T>>
    where
        for<'r> Marker:
            drizzle_core::row::DecodeQuery<&'r SQLiteRow, DecodedRow, T, Grouped, Proof>,
    {
        let (sql, bound) = self.bind(params)?;
        let params: Vec<_> = bound.iter().collect();
        decode_selected::<Marker, T>(&fetch(conn, sql, &params).await?)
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
    /// The same checks as the query builder's `get`.
    pub async fn get<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<T>>
    where
        for<'r> Marker:
            drizzle_core::row::DecodeQuery<&'r SQLiteRow, DecodedRow, T, Grouped, Proof>,
    {
        let (sql, bound) = self.bind(params)?;
        let params: Vec<_> = bound.iter().collect();
        let mut rows = fetch(conn, sql, &params).await?;
        rows.truncate(1);
        Ok(decode_selected::<Marker, T>(&rows)?.pop())
    }
}
