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

use crate::builder::sqlite::durable::{DurableStorage, run};
use crate::builder::sqlite::rows::Rows;

/// A query being built inside a [`Transaction`]. It has the same clause
/// methods as the connection's builder; run it with `.execute()`, `.all()`,
/// `.get()`, or `.rows()`.
pub type TransactionBuilder<'tx, Schema, Builder, State> =
    crate::builder::sqlite::common::DrizzleBuilder<
        'tx,
        &'tx Transaction<Schema>,
        Schema,
        Builder,
        State,
    >;

use crate::builder::sqlite::durable::prepared;
use drizzle_core::prepared::prepare_render;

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

    crate::builder::attached::start_methods! {
        (sqlite, drizzle_sqlite, SQLiteValue, SQLiteSchemaType); &'db Self; [&'db self] self
    }

    crate::builder::run::statement_methods! {
        SQLiteValue, for<'r> &'r SQLiteRow;
        execute;
        all;
        /// Every row is fetched and decoded before this returns.
        rows;
        /// Rows after the first are ignored; add `.limit(1)` to a query that could
        /// match many.
        get;
    }

    crate::builder::sqlite::common::sqlite_pragma_method!(transaction [] []);
}

// =============================================================================
// Terminal methods on TransactionBuilder (execute / all / get)
// =============================================================================

impl<Schema> run::Runner for Transaction<Schema> {
    fn storage(&self) -> &::worker::SqlStorage {
        self.conn.sql()
    }
}

crate::builder::run::query_methods! {
    impl[] TransactionBuilder<'_>, for<'r> &'r SQLiteRow;
    execute;
    all;
    /// Every row is fetched and decoded before this returns.
    rows;
    /// Rows after the first are ignored; add `.limit(1)` to a query that could
    /// match many.
    get;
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

impl<Schema> crate::builder::prepared::Prepares for &Transaction<Schema> {
    type PreparedDriver = DurableStorage;
}

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    impl[Schema] SQLiteValue<'q>, &'db Transaction<Schema>, for<'r> &'r SQLiteRow
}
