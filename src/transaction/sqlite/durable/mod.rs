//! Transaction wrapper for the Durable Objects SQL driver.
//!
//! Obtained via
//! [`Drizzle::transaction`](crate::builder::sqlite::durable::Drizzle::transaction).
//! Supports the same query-builder surface as `Drizzle` plus nested
//! savepoints through [`Transaction::savepoint`]. Both run through the
//! storage's `transactionSync`; see
//! [`DurableStorage`](crate::builder::sqlite::durable::DurableStorage).

use drizzle_core::error::DrizzleError;
use drizzle_core::traits::ToSQL;

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{
        self, QueryBuilder, delete::DeleteBuilder, insert::InsertBuilder, select::SelectBuilder,
        update::UpdateBuilder,
    },
    builder::{DeleteInitial, InsertInitial, SelectInitial, UpdateInitial},
    row::SQLiteRow,
    traits::SQLiteTable,
    values::SQLiteValue,
};

use crate::builder::sqlite::durable::{DurableStorage, fetch, run};
use crate::builder::sqlite::js::decode_selected;
use crate::builder::sqlite::rows::Rows;

/// A query being built inside a [`Transaction`]. It has the same clause
/// methods as the connection's builder; run it with `.execute()`, `.all()`,
/// `.get()`, or `.rows()`.
pub type TransactionBuilder<'tx, Schema, Builder, State> =
    crate::transaction::sqlite::typestate::TransactionBuilder<
        'tx,
        Transaction<Schema>,
        Schema,
        Builder,
        State,
    >;

use crate::builder::sqlite::durable::prepared;
use drizzle_core::prepared::prepare_render;

crate::drizzle_tx_prepare_impl!();

/// An open Durable Object transaction, passed to the closure given to
/// `transaction`.
///
/// Provides the same query-building surface as
/// [`Drizzle`](crate::builder::sqlite::durable::Drizzle) plus
/// [`Transaction::savepoint`] for nested savepoints.
pub struct Transaction<Schema = ()> {
    conn: DurableStorage,
    schema: Schema,
}

impl<Schema> std::fmt::Debug for Transaction<Schema> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transaction").finish()
    }
}

impl<Schema> Transaction<Schema> {
    pub(crate) fn new(conn: DurableStorage, schema: Schema) -> Self {
        Self { conn, schema }
    }

    /// Returns the schema value the database handle was created with.
    #[inline]
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Returns the storage this transaction runs on.
    #[inline]
    pub fn inner(&self) -> &DurableStorage {
        &self.conn
    }

    /// Runs `f` inside a savepoint nested in this transaction.
    ///
    /// The callback receives a reference to this transaction for executing
    /// queries. If the callback returns `Ok`, the savepoint is released. If
    /// it returns `Err` or panics, the savepoint is rolled back. The outer
    /// transaction is unaffected either way. Savepoints can be nested; the
    /// runtime's `transactionSync` gives each level its own savepoint.
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or [`DrizzleError::TransactionError`] when
    /// the runtime fails to release the savepoint.
    pub fn savepoint<F, R>(&self, f: F) -> drizzle_core::error::Result<R>
    where
        F: FnOnce(&Self) -> drizzle_core::error::Result<R>,
    {
        self.conn.transaction(|| f(self))
    }

    sqlite_transaction_constructors!();

    /// Runs any SQL value inside the transaction and returns the number of rows
    /// it wrote.
    ///
    /// # Errors
    ///
    /// Returns an error with the runtime's message when the
    /// statement fails.
    pub fn execute<'q, T>(&self, query: T) -> drizzle_core::error::Result<u64>
    where
        T: ToSQL<'q, SQLiteValue<'q>>,
    {
        let sql = query.to_sql();
        let (sql, params) = sql.build();
        run(self.conn.sql(), &sql, &params)
    }

    crate::builder::sqlite::common::sqlite_pragma_method!(transaction [], |this, sql| fetch(this.conn.sql(), &sql.sql(), &[]));

    /// Runs any SQL value inside the transaction and collects its rows into `C`
    /// (for example `Vec<R>`).
    ///
    /// Each row is decoded with `R: TryFrom<&SQLiteRow>`, which the generated
    /// `Select*` models and `SQLiteFromRow` types implement. Prefer the
    /// builder's own `.all()`: this method skips its compile-time scope and
    /// `NULL` checks.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded into
    /// `R`.
    pub fn all<'q, T, R, C>(&self, query: T) -> drizzle_core::error::Result<C>
    where
        R: for<'r> TryFrom<&'r SQLiteRow>,
        for<'r> <R as TryFrom<&'r SQLiteRow>>::Error: Into<DrizzleError>,
        T: ToSQL<'q, SQLiteValue<'q>>,
        C: Default + Extend<R>,
    {
        let mut out = C::default();
        for row in self.rows(query)? {
            out.extend([row?]);
        }
        Ok(out)
    }

    /// Runs any SQL value inside the transaction and returns its rows decoded into `R`, all fetched
    /// before this returns.
    ///
    /// Like [`all`](Self::all), this skips the builder's compile-time checks.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded into
    /// `R`.
    pub fn rows<'q, T, R>(&self, query: T) -> drizzle_core::error::Result<Rows<R>>
    where
        R: for<'r> TryFrom<&'r SQLiteRow>,
        for<'r> <R as TryFrom<&'r SQLiteRow>>::Error: Into<DrizzleError>,
        T: ToSQL<'q, SQLiteValue<'q>>,
    {
        let sql = query.to_sql();
        let (sql, params) = sql.build();
        let rows = fetch(self.conn.sql(), &sql, &params)?;
        let rows = rows.iter().map(|row| R::try_from(row).map_err(Into::into));
        Ok(Rows::new(rows.collect::<drizzle_core::error::Result<_>>()?))
    }

    /// Runs any SQL value inside the transaction and decodes its first row into `R`.
    ///
    /// Like [`all`](Self::all), this skips the builder's compile-time checks.
    /// Every row is still read; add `LIMIT 1` when the query could match many.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the row cannot be decoded into
    /// `R`.
    pub fn get<'q, T, R>(&self, query: T) -> drizzle_core::error::Result<Option<R>>
    where
        R: for<'r> TryFrom<&'r SQLiteRow>,
        for<'r> <R as TryFrom<&'r SQLiteRow>>::Error: Into<DrizzleError>,
        T: ToSQL<'q, SQLiteValue<'q>>,
    {
        let sql = query.to_sql();
        let (sql, params) = sql.build();
        let rows = fetch(self.conn.sql(), &sql, &params)?;
        let first = rows.first().map(R::try_from);
        first.transpose().map_err(Into::into)
    }
}

// =============================================================================
// Terminal methods on TransactionBuilder (execute / all / get)
// =============================================================================

#[cfg(feature = "durable")]
impl<'tx, 'q, Schema, State, Table, Mk, Rw, Grouped>
    TransactionBuilder<'tx, Schema, QueryBuilder<'q, Schema, State, Table, Mk, Rw, Grouped>, State>
{
    /// Runs the statement inside the transaction and returns the number of
    /// rows it wrote.
    ///
    /// # Errors
    ///
    /// Returns an error with the runtime's message when the
    /// statement fails.
    pub fn execute(self) -> drizzle_core::error::Result<u64>
    where
        State: builder::ExecutableState,
    {
        let (sql, params) = self.builder.sql.build();
        run(self.runner.conn.sql(), &sql, &params)
    }

    /// Runs the query inside the transaction and decodes every row into `R`.
    ///
    /// `R` is usually the generated `Select*` model (for `select(())`), a
    /// tuple matching the selected columns, or a type deriving
    /// [`SQLiteFromRow`](crate::sqlite::SQLiteFromRow).
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded into
    /// `R`.
    ///
    /// # Compile-time checks
    ///
    /// The call does not compile unless every column the query reads belongs to
    /// a table in its `FROM`/`JOIN` list, `R` matches the selection (with
    /// `Option<T>` wherever a value can be `NULL`), and, with
    /// `GROUP BY` or next to an aggregate, each selected column is grouped.
    pub fn all<R, Proof>(self) -> drizzle_core::error::Result<Vec<R>>
    where
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::DecodeQuery<&'r SQLiteRow, Rw, R, Grouped, Proof>,
    {
        let (sql, params) = self.builder.sql.build();
        decode_selected::<Mk, R>(&fetch(self.runner.conn.sql(), &sql, &params)?)
    }

    /// Runs the query inside the transaction and returns an iterator over its rows, decoded into
    /// the row type the query infers from its selection.
    ///
    /// Every row is fetched and decoded before this returns.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded.
    ///
    /// # Compile-time checks
    ///
    /// The same scope and grouping checks as [`all`](Self::all).
    pub fn rows<R, Proof>(self) -> drizzle_core::error::Result<Rows<R>>
    where
        Mk: drizzle_core::row::InferRow<Rw, Proof, Row = R>,
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::DecodeQuery<&'r SQLiteRow, Rw, R, Grouped, Proof>,
    {
        let (sql, params) = self.builder.sql.build();
        let rows = fetch(self.runner.conn.sql(), &sql, &params)?;
        decode_selected::<Mk, R>(&rows).map(Rows::new)
    }

    /// Runs the query inside the transaction and decodes its first row into `R`.
    ///
    /// Every row is still read; add `.limit(1)` when the query could match
    /// many.
    ///
    /// Returns `None` when no row matches. A query that always returns one
    /// row (only aggregates, with no GROUP BY, HAVING, ORDER BY, LIMIT, OFFSET
    /// or set operation) returns the row itself, and fails with
    /// [`DrizzleError::NotFound`](drizzle_core::error::DrizzleError::NotFound)
    /// if the database returns none.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the row cannot be decoded into
    /// `R`.
    ///
    /// # Compile-time checks
    ///
    /// The same checks as [`all`](Self::all).
    pub fn get<R, Proof>(
        self,
    ) -> drizzle_core::error::Result<drizzle_core::row::GetRow<Mk, Grouped, State, R>>
    where
        Mk: drizzle_core::row::QueryRows<Grouped, State>,
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::DecodeQuery<&'r SQLiteRow, Rw, R, Grouped, Proof>,
    {
        let (sql, params) = self.builder.sql.build();
        let mut rows = fetch(self.runner.conn.sql(), &sql, &params)?;
        rows.truncate(1);
        let first = decode_selected::<Mk, R>(&rows)?.pop();
        drizzle_core::row::first_row::<Mk, Grouped, State, R>(first)
    }
}

// =============================================================================
// Query API: transaction-scoped find_many / find_first
// =============================================================================

#[cfg(feature = "query")]
use crate::builder::sqlite::common;

#[cfg(feature = "query")]
impl<Schema> Transaction<Schema> {
    /// Starts a relational query inside this transaction, like the database
    /// handle's `query`. It sees the transaction's uncommitted writes.
    pub fn query<'a, T>(&self, _table: T) -> common::DrizzleQueryBuilder<'_, 'a, &Self, Schema, T>
    where
        T: drizzle_core::query::QueryTable,
    {
        common::DrizzleQueryBuilder::new(self)
    }
}

#[cfg(feature = "query")]
impl<Schema> common::RelationalPreparedDriver for &Transaction<Schema> {
    type PreparedDriver = DurableStorage;
}

#[cfg(feature = "query")]
impl<Schema> Transaction<Schema> {
    /// Runs a rendered relational query and maps its rows through `decode`.
    pub(crate) fn load_relational<R>(
        &self,
        query: drizzle_core::sql::SQL<'_, SQLiteValue<'_>>,
        decode: impl FnMut(drizzle_core::query::JsonQueryRow) -> drizzle_core::error::Result<R>,
    ) -> drizzle_core::error::Result<Vec<R>> {
        crate::builder::sqlite::durable::load_relational(&self.conn, &query, decode)
    }
}

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    impl[Schema] SQLiteValue<'q>, &'db Transaction<Schema>, for<'r> drizzle_core::query::JsonQueryRow
}
