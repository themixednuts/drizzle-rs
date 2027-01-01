use drizzle_core::dialect::ParamStyle;
use drizzle_core::error::{QueryContext, Result, ResultExt};
use drizzle_core::param::ParamBind;
use drizzle_sqlite::values::SQLiteValue;

use rusqlite::{Connection, OptionalExtension as _, Row, params_from_iter};

use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};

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
    pub fn execute<'b, const N: usize>(
        &'b self,
        conn: &Connection,
        params: [ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> Result<u64> {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "prepared.execute");
        let (sql_str, params) = {
            #[cfg(feature = "profiling")]
            drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "prepared.execute.bind");
            self.bind(params)?
        };

        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "prepared.execute.db");
        conn.prepare_cached(sql_str)
            .and_then(|mut stmt| {
                super::run::run_statement(&mut stmt, params_from_iter(params.iter()))
            })
            .with_query(|| QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>()))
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
    pub fn all<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &Connection,
        params: [ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> Result<Vec<T>>
    where
        for<'r> Marker: drizzle_core::row::DecodeQuery<&'r Row<'r>, DecodedRow, T, Grouped, Proof>,
    {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "prepared.all");
        let (sql_str, params) = self.bind(params)?;

        let mut stmt = conn
            .prepare_cached(sql_str)
            .with_query(|| QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>()))?;

        let mut rows = stmt
            .query_and_then(params_from_iter(params.iter()), |row| {
                <Marker as drizzle_core::row::DecodeSelectedRef<&Row<'_>, T>>::decode(row)
            })
            .with_query(|| QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>()))?;

        let (lower, _) = rows.size_hint();
        let mut results = Vec::with_capacity(lower);
        for row in rows {
            results.push(row?);
        }

        Ok(results)
    }

    /// Binds `params`, runs the query, and decodes its first row into `T`.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra), the database
    /// error when the query fails, or a decode error when the row does not fit `T`.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `get`.
    pub fn get<'b, T, Proof, const N: usize>(
        &'b self,
        conn: &Connection,
        params: [ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> Result<Option<T>>
    where
        for<'r> Marker: drizzle_core::row::DecodeQuery<&'r Row<'r>, DecodedRow, T, Grouped, Proof>,
    {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "prepared.get");
        let (sql_str, params) = self.bind(params)?;

        let mut stmt = conn
            .prepare_cached(sql_str)
            .with_query(|| QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>()))?;

        stmt.query_row(params_from_iter(params.iter()), |row| {
            Ok(<Marker as drizzle_core::row::DecodeSelectedRef<
                &Row<'_>,
                T,
            >>::decode(row))
        })
        .optional()
        .with_query(|| QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>()))?
        .transpose()
    }
}
