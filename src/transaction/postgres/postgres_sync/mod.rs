use drizzle_core::error::{DrizzleError, QueryContext};
use drizzle_postgres::builder::{DeleteInitial, InsertInitial, SelectInitial, UpdateInitial};
use drizzle_postgres::traits::PostgresTable;
use postgres::fallible_iterator::FallibleIterator;
use postgres::{Row, Transaction as PgTransaction};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::atomic::AtomicU32;

use crate::transaction::savepoint::{AbortState, sync_savepoint_tracking};

/// Returns an error indicating the transaction has already been consumed.
fn tx_consumed_error() -> DrizzleError {
    DrizzleError::TransactionError("Transaction already consumed".into())
}

use drizzle_postgres::builder::{
    self, QueryBuilder, delete::DeleteBuilder, insert::InsertBuilder, select::SelectBuilder,
    update::UpdateBuilder,
};
use drizzle_postgres::common::PostgresTransactionType;
use drizzle_postgres::transaction::{IsolationLevel, SnapshotId, TransactionConfig};

use crate::transaction::postgres::{EXPORT_SNAPSHOT_SQL, exported_snapshot};
use drizzle_postgres::values::PostgresValue;
use smallvec::SmallVec;

use crate::builder::postgres::common;
use crate::builder::postgres::postgres_sync::{Rows, prepared::StatementCache};
use crate::builder::postgres::prepared_common::{named::params as materialize_params, unnamed};
use crate::builder::postgres::run::blocking as run;

/// A query being built inside a [`Transaction`]. It has the same clause
/// methods as the connection's builder; run it with `.execute()`, `.all()`,
/// `.get()`, or `.rows()`.
pub type TransactionBuilder<'tx, 'conn, Schema, Builder, State> =
    crate::transaction::postgres::typestate::TransactionBuilder<
        'tx,
        &'tx Transaction<'conn, Schema>,
        Schema,
        Builder,
        State,
    >;

use crate::builder::postgres::postgres_sync::prepared;
use drizzle_core::prepared::prepare_render;

crate::drizzle_tx_prepare_impl!('conn);

/// An open PostgreSQL transaction, passed to the closure given to
/// `transaction`.
///
/// It has the same query methods as the database handle (`select`,
/// `insert`, `update`, `delete`, `with`), plus `savepoint` for nested
/// rollback points. It commits or rolls back when the closure returns.
pub struct Transaction<'conn, Schema = ()> {
    tx: RefCell<Option<PgTransaction<'conn>>>,
    config: TransactionConfig,
    savepoint_depth: AtomicU32,
    aborted: AbortState,
    schema: Schema,
    client_id: u64,
    statement_cache: StatementCache,
    pooler: bool,
}

impl<Schema> std::fmt::Debug for Transaction<'_, Schema> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transaction")
            .field("config", &self.config)
            .field("is_active", &self.tx.borrow().is_some())
            .finish()
    }
}

impl<'conn, Schema> Transaction<'conn, Schema> {
    /// Wraps a driver transaction that has already begun.
    pub(crate) const fn new(
        tx: PgTransaction<'conn>,
        config: TransactionConfig,
        schema: Schema,
        client_id: u64,
        statement_cache: StatementCache,
        pooler: bool,
    ) -> Self {
        Self {
            tx: RefCell::new(Some(tx)),
            config,
            savepoint_depth: AtomicU32::new(0),
            aborted: AbortState::new(),
            schema,
            client_id,
            statement_cache,
            pooler,
        }
    }

    /// Returns the schema value the database handle was created with.
    #[inline]
    pub const fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Returns the isolation level as the older `PostgresTransactionType`.
    ///
    /// This cannot distinguish server-default isolation from explicit
    /// `READ COMMITTED`. Use [`Self::config`] when that distinction matters.
    #[deprecated(since = "0.2.0", note = "use config()")]
    #[inline]
    pub const fn tx_type(&self) -> PostgresTransactionType {
        match self.config.isolation() {
            None | Some(IsolationLevel::ReadCommitted) => PostgresTransactionType::ReadCommitted,
            Some(IsolationLevel::ReadUncommitted) => PostgresTransactionType::ReadUncommitted,
            Some(IsolationLevel::RepeatableRead) => PostgresTransactionType::RepeatableRead,
            Some(IsolationLevel::Serializable) => PostgresTransactionType::Serializable,
        }
    }

    /// Returns the configuration this transaction was started with.
    #[inline]
    pub const fn config(&self) -> TransactionConfig {
        self.config
    }

    /// Exports this transaction's snapshot (`pg_export_snapshot()`).
    ///
    /// A transaction started on another connection with
    /// [`ConfigBuilder::snapshot`](drizzle_postgres::transaction::ConfigBuilder::snapshot)
    /// then sees the same data as this one, which lets several connections
    /// read one consistent state in parallel. The id can be imported only
    /// while this transaction is open.
    ///
    /// # Errors
    ///
    /// Returns an error when the transaction was already consumed or the
    /// query fails.
    pub fn snapshot(&self) -> drizzle_core::error::Result<SnapshotId> {
        let mut tx_ref = self.tx.borrow_mut();
        let tx = tx_ref.as_mut().ok_or_else(tx_consumed_error)?;
        let row = tx
            .query_one(EXPORT_SNAPSHOT_SQL, &[])
            .map_err(|error| self.statement_error(error, EXPORT_SNAPSHOT_SQL, &[]))?;
        let id: &str = row.try_get(0).map_err(DrizzleError::from)?;
        exported_snapshot(id)
    }

    /// Converts a driver error from a statement run in this transaction,
    /// with the statement's SQL and parameters.
    ///
    /// A server error aborts a PostgreSQL transaction (every later statement
    /// fails and `COMMIT` rolls back), so it is recorded: committing then
    /// reports the rollback instead of success.
    fn statement_error(
        &self,
        error: postgres::Error,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> DrizzleError {
        if error.as_db_error().is_some() {
            self.aborted.mark();
        }
        // A stale cached statement cannot be retried here (the error aborted
        // the transaction), but later work must not reuse it.
        if crate::builder::postgres::postgres_sync::prepared::is_stale_statement(&error) {
            self.statement_cache.clear_client(self.client_id);
        }
        DrizzleError::QueryFailed {
            ctx: Box::new(QueryContext::new(sql, params)),
            source: Box::new(DrizzleError::from(error)),
        }
    }

    /// Executes a raw SQL string with no parameters.
    fn execute_raw(&self, sql: &str) -> drizzle_core::error::Result<()> {
        let mut tx_ref = self.tx.borrow_mut();
        let tx = tx_ref.as_mut().ok_or_else(tx_consumed_error)?;
        tx.execute(sql, &[]).map_err(DrizzleError::from)?;
        Ok(())
    }

    /// Runs `f` inside a savepoint nested in this transaction.
    ///
    /// The callback receives a reference to this transaction for executing
    /// queries. If the callback returns `Ok`, the savepoint is released.
    /// If it returns `Err` or panics, the savepoint is rolled back.
    /// The outer transaction is unaffected either way.
    ///
    /// A savepoint whose callback returns `Ok` after one of its statements
    /// failed on the server is rolled back too, and the call fails: the
    /// failed statement aborted the transaction, and rolling back to the
    /// savepoint is what recovers it.
    ///
    /// Savepoints can be nested — each level gets its own savepoint name.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use drizzle::postgres::prelude::*;
    /// # use drizzle::postgres::sync::Drizzle;
    /// # use drizzle::postgres::TransactionConfig;
    /// # #[PostgresTable] struct User { #[column(serial, primary)] id: i32, name: String }
    /// # #[derive(PostgresSchema)] struct S { user: User }
    /// # fn main() -> drizzle::Result<()> {
    /// # let client = ::postgres::Client::connect("host=localhost user=postgres", ::postgres::NoTls)?;
    /// # let (mut db, S { user }) = Drizzle::new(client);
    /// db.transaction(TransactionConfig::default(), |tx| {
    ///     tx.insert(user).values([InsertUser::new("Alice")]).execute()?;
    ///
    ///     // This savepoint fails — only its changes roll back
    ///     let _: Result<(), _> = tx.savepoint(|stx| {
    ///         stx.insert(user).values([InsertUser::new("Bad")]).execute()?;
    ///         Err(drizzle::error::DrizzleError::Other("oops".into()))
    ///     });
    ///
    ///     let users: Vec<SelectUser> = tx.select(()).from(user).all()?;
    ///     assert_eq!(users.len(), 1); // only Alice
    ///     Ok(())
    /// })?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or an error when `SAVEPOINT`, `RELEASE`, or
    /// `ROLLBACK TO` fails. When cleanup after an `Err` also fails, both
    /// errors are reported together.
    pub fn savepoint<F, R>(&self, f: F) -> drizzle_core::error::Result<R>
    where
        F: FnOnce(&Self) -> drizzle_core::error::Result<R>,
    {
        sync_savepoint_tracking(
            &self.savepoint_depth,
            &self.aborted,
            |sql| self.execute_raw(sql),
            || f(self),
        )
    }

    postgres_transaction_constructors!('conn);

    crate::builder::run::statement_methods! {
        PostgresValue, for<'r> &'r Row;
        execute;
        all;
        /// Every row is fetched before this returns, and decoded when it is read.
        rows;
        /// The query must not return more than one row; add `.limit(1)` if it
        /// could.
        get;
    }

    crate::builder::postgres::common::postgres_setting_method!(transaction [], blocking);

    /// Starts a relational query inside this transaction, like the database
    /// handle's `query`. It sees the transaction's uncommitted writes.
    #[cfg(feature = "query")]
    pub fn query<'a, T>(&self, _table: T) -> common::DrizzleQueryBuilder<'_, 'a, &Self, Schema, T>
    where
        T: drizzle_core::query::QueryTable,
    {
        common::DrizzleQueryBuilder::new(self)
    }

    /// Commits the transaction.
    pub(crate) fn commit(self) -> drizzle_core::error::Result<()> {
        let tx = self.tx.borrow_mut().take().ok_or_else(tx_consumed_error)?;
        // PostgreSQL answers COMMIT in an aborted transaction by rolling back
        // without an error; report it instead of returning `Ok`.
        if self.aborted.is_aborted() {
            tx.rollback().map_err(DrizzleError::from)?;
            return Err(crate::transaction::savepoint::aborted_transaction_error());
        }
        tx.commit().map_err(DrizzleError::from)
    }

    /// Rolls back the transaction.
    pub(crate) fn rollback(self) -> drizzle_core::error::Result<()> {
        let tx = self.tx.borrow_mut().take().ok_or_else(tx_consumed_error)?;
        tx.rollback().map_err(DrizzleError::from)
    }
}

#[cfg(feature = "query")]
impl<Schema> common::RelationalPreparedDriver for &Transaction<'_, Schema> {
    type PreparedDriver = postgres::Client;
}

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    impl['conn, Schema] PostgresValue<'q>, &'db Transaction<'conn, Schema>, for<'r> &'r Row
}

// `TransactionBuilder<CTEInit>::select` and `.with` are now provided by
// the shared `DrizzleBuilder` typestate impls (see
// `crate::builder::postgres::common`).

// An unnamed statement in pooler mode, else the connection's cached one.
impl<Schema> run::Runner for Transaction<'_, Schema> {
    type Row = Row;

    fn run_execute(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<u64> {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.sync", "tx.execute");
        let mut tx_ref = self.tx.borrow_mut();
        let tx = tx_ref.as_mut().ok_or_else(tx_consumed_error)?;
        let result = if self.pooler {
            tx.execute_typed(sql, &unnamed::params(params))
        } else {
            let (param_types, param_refs) = materialize_params(params);
            self.statement_cache
                .transaction_statement(self.client_id, tx, sql, &param_types)
                .and_then(|statement| tx.execute(&statement, &param_refs[..]))
        };
        result.map_err(|error| self.statement_error(error, sql, params))
    }

    fn run_query(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<Vec<Row>> {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.sync", "tx.query");
        let mut tx_ref = self.tx.borrow_mut();
        let tx = tx_ref.as_mut().ok_or_else(tx_consumed_error)?;
        let result = if self.pooler {
            tx.query_typed(sql, &unnamed::params(params))
        } else {
            let (param_types, param_refs) = materialize_params(params);
            self.statement_cache
                .transaction_statement(self.client_id, tx, sql, &param_types)
                .and_then(|statement| tx.query(&statement, &param_refs[..]))
        };
        result.map_err(|error| self.statement_error(error, sql, params))
    }

    fn run_query_opt(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<Option<Row>> {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.sync", "tx.query_opt");
        let mut tx_ref = self.tx.borrow_mut();
        let tx = tx_ref.as_mut().ok_or_else(tx_consumed_error)?;
        let result = if self.pooler {
            tx.query_typed_opt(sql, &unnamed::params(params))
        } else {
            let (param_types, param_refs) = materialize_params(params);
            self.statement_cache
                .transaction_statement(self.client_id, tx, sql, &param_types)
                .and_then(|statement| tx.query_opt(&statement, &param_refs[..]))
        };
        result.map_err(|error| self.statement_error(error, sql, params))
    }
}

crate::builder::run::query_methods! {
    impl[] TransactionBuilder<'_, '_>, for<'r> &'r Row;
    execute;
    all;
    /// Every row is fetched before this returns, and decoded when it is read.
    rows;
    /// The query must not return more than one row; add `.limit(1)` if it
    /// could.
    get;
}

// `ToSQL for TransactionBuilder` is now provided by the shared `DrizzleBuilder`
// impl in `crate::builder::postgres::common`.
