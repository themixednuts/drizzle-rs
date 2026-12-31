//! Prepared statements for the blocking MySQL adapter.

use drizzle_core::{
    error::Result,
    param::ParamBind,
    row::{DecodeQuery, DecodeSelectedRef},
};
use drizzle_mysql::{MySQLMutationResult, MySQLRow, values::MySQLValue};
use mysql::{Row, prelude::Queryable};

use crate::builder::mysql::driver_common::{BlockingPreparedAdapter, QueryOutput};
use crate::builder::prepared::PreparedStatement as SharedPreparedStatement;

use super::{execute_request, initialize_session, query_first_request, query_request};

/// A query prepared for this driver: rendered once, ready to run many times with
/// new placeholder values. It borrows the values embedded in the query.
pub type PreparedStatement<'q, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<
        'q,
        MySQLValue<'q>,
        BlockingPreparedAdapter,
        Marker,
        DecodedRow,
        Grouped,
    >;

impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
    /// Binds `params`, runs the statement, and returns the affected-row count
    /// and the last insert id.
    ///
    /// # Errors
    ///
    /// Returns an error if parameter binding, session initialization, or
    /// statement execution fails.
    pub fn execute<'b>(
        &'b self,
        connection: &mut impl Queryable,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<MySQLMutationResult> {
        initialize_session(connection)?;
        let (sql, values) = self.bind(params)?;
        execute_request(connection, sql, &values)
    }

    /// Binds `params`, runs the query, and decodes every row.
    ///
    /// # Errors
    ///
    /// Returns an error if parameter binding, execution, or row decoding fails.
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `all`.
    pub fn all<'b, R, Proof>(
        &'b self,
        connection: &mut impl Queryable,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<Vec<R>>
    where
        for<'row> Marker: DecodeQuery<&'row MySQLRow<'row, Row>, DecodedRow, R, Grouped, Proof>,
    {
        initialize_session(connection)?;
        let (sql, values) = self.bind(params)?;
        let values = values.into_vec();
        let rows = query_request(connection, sql, &values)?;
        QueryOutput::new(sql.to_owned(), values, rows)
            .decode_all(|row| <Marker as DecodeSelectedRef<_, R>>::decode(row))
    }

    /// Binds `params`, runs the query, and decodes its first row.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns an error when parameter binding, execution, or decoding fails.
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `get`.
    pub fn get<'b, R, Proof>(
        &'b self,
        connection: &mut impl Queryable,
        params: impl IntoIterator<Item = ParamBind<'b, MySQLValue<'b>>>,
    ) -> Result<Option<R>>
    where
        for<'row> Marker: DecodeQuery<&'row MySQLRow<'row, Row>, DecodedRow, R, Grouped, Proof>,
    {
        initialize_session(connection)?;
        let (sql, values) = self.bind(params)?;
        let values = values.into_vec();
        let rows = query_first_request(connection, sql, &values)?
            .into_iter()
            .collect();
        QueryOutput::new(sql.to_owned(), values, rows)
            .decode_first(|row| <Marker as DecodeSelectedRef<_, R>>::decode(row))
    }
}
