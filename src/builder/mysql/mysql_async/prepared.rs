//! Detached prepared statements for the Tokio MySQL adapter.

use drizzle_core::{
    error::Result,
    param::ParamBind,
    row::{DecodeQuery, DecodeSelectedRef},
};
use drizzle_mysql::{MySQLMutationResult, MySQLRow, values::MySQLValue};
use mysql_async::{Row, prelude::ToConnection};

use crate::builder::mysql::driver_common::{QueryOutput, TokioPreparedAdapter};
use crate::builder::prepared::PreparedStatement as SharedPreparedStatement;

use super::{execute_request, initialize_session, query_first_request, query_request};

/// A reusable prepared MySQL statement borrowing its SQL values.
pub type PreparedStatement<'q, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<'q, MySQLValue<'q>, TokioPreparedAdapter, Marker, DecodedRow, Grouped>;

impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
    /// Executes the prepared statement and returns normalized MySQL mutation metadata.
    ///
    /// Resolving a pool-like input checks out one connection for this call.
    ///
    /// # Errors
    ///
    /// Returns an error if connection resolution, parameter binding, session
    /// initialization, or statement execution fails.
    pub async fn execute<'b, 'connection, 'transaction, Connection>(
        &'b self,
        connection: Connection,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<MySQLMutationResult>
    where
        'transaction: 'connection,
        Connection: ToConnection<'connection, 'transaction>,
    {
        let mut connection = connection
            .to_connection()
            .resolve()
            .await
            .map_err(super::driver_error)?;
        initialize_session(&mut connection).await?;
        let (sql, values) = self.bind(params)?;
        execute_request(&mut connection, sql, &values).await
    }

    /// Executes the prepared query and decodes every returned row.
    ///
    /// Rows are fully materialized before the resolved connection is released.
    ///
    /// # Errors
    ///
    /// Returns an error if connection resolution, parameter binding, execution,
    /// or row decoding fails.
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `all`.
    pub async fn all<'b, 'connection, 'transaction, Connection, R, Proof>(
        &'b self,
        connection: Connection,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<Vec<R>>
    where
        'transaction: 'connection,
        Connection: ToConnection<'connection, 'transaction>,
        for<'row> Marker: DecodeQuery<&'row MySQLRow<'row, Row>, DecodedRow, R, Grouped, Proof>,
    {
        let mut connection = connection
            .to_connection()
            .resolve()
            .await
            .map_err(super::driver_error)?;
        initialize_session(&mut connection).await?;
        let (sql, values) = self.bind(params)?;
        let values = values.into_vec();
        let rows = query_request(&mut connection, sql, &values).await?;
        QueryOutput::new(sql.to_owned(), values, rows)
            .decode_all(|row| <Marker as DecodeSelectedRef<_, R>>::decode(row))
    }

    /// Executes the prepared query and decodes its first row.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns an error when connection resolution, parameter binding,
    /// execution, or decoding fails.
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `get`.
    pub async fn get<'b, 'connection, 'transaction, Connection, R, Proof>(
        &'b self,
        connection: Connection,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<Option<R>>
    where
        'transaction: 'connection,
        Connection: ToConnection<'connection, 'transaction>,
        for<'row> Marker: DecodeQuery<&'row MySQLRow<'row, Row>, DecodedRow, R, Grouped, Proof>,
    {
        let mut connection = connection
            .to_connection()
            .resolve()
            .await
            .map_err(super::driver_error)?;
        initialize_session(&mut connection).await?;
        let (sql, values) = self.bind(params)?;
        let values = values.into_vec();
        let rows = query_first_request(&mut connection, sql, &values)
            .await?
            .into_iter()
            .collect();
        QueryOutput::new(sql.to_owned(), values, rows)
            .decode_first(|row| <Marker as DecodeSelectedRef<_, R>>::decode(row))
    }
}
