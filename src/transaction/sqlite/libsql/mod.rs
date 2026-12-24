use crate::builder::sqlite::rows::LibsqlRows as Rows;
use crate::transaction::savepoint::{AsyncSavepointState, async_savepoint};
use drizzle_core::error::DrizzleError;
#[cfg(feature = "sqlite")]
use drizzle_sqlite::builder::{DeleteInitial, InsertInitial, SelectInitial, UpdateInitial};
#[cfg(feature = "sqlite")]
use drizzle_sqlite::traits::SQLiteTable;
use libsql::Row;
use std::marker::PhantomData;

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{
        self, QueryBuilder, delete::DeleteBuilder, insert::InsertBuilder, select::SelectBuilder,
        update::UpdateBuilder,
    },
    connection::SQLiteTransactionType,
    values::SQLiteValue,
};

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

use crate::builder::sqlite::libsql::{prepared, run};
use drizzle_core::prepared::prepare_render;

/// An open libsql transaction, passed to the closure given to `transaction`.
///
/// It has the same query methods as the database handle (`select`,
/// `insert`, `update`, `delete`, `with`), plus `savepoint` for nested
/// rollback points. It commits or rolls back when the closure returns.
///
/// If a savepoint future is cancelled or its cleanup fails, every later
/// query on the transaction returns `DrizzleError::TransactionError`.
pub struct Transaction<Schema = ()> {
    tx: libsql::Transaction,
    tx_type: SQLiteTransactionType,
    savepoints: AsyncSavepointState,
    schema: Schema,
}

impl<Schema> std::fmt::Debug for Transaction<Schema> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transaction")
            .field("tx_type", &self.tx_type)
            .field("savepoints", &self.savepoints)
            .finish_non_exhaustive()
    }
}

impl<Schema> Transaction<Schema> {
    /// Wraps a driver transaction that has already begun.
    pub(crate) fn new(
        tx: libsql::Transaction,
        tx_type: SQLiteTransactionType,
        schema: Schema,
    ) -> Self {
        Self {
            tx,
            tx_type,
            savepoints: AsyncSavepointState::new(),
            schema,
        }
    }

    /// Returns the schema value the database handle was created with.
    #[inline]
    pub const fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Returns the driver's transaction, for calls drizzle does not cover,
    /// such as running a prepared statement inside this transaction.
    #[inline]
    pub const fn inner(&self) -> &libsql::Transaction {
        &self.tx
    }

    /// Returns the mode the transaction was started with (`DEFERRED`,
    /// `IMMEDIATE`, or `EXCLUSIVE`).
    #[inline]
    pub const fn tx_type(&self) -> SQLiteTransactionType {
        self.tx_type
    }

    /// Executes a raw SQL string with no parameters.
    async fn execute_raw(&self, sql: &str) -> Result<(), DrizzleError> {
        self.savepoints.ensure_usable()?;
        self.tx.execute(sql, ()).await?;
        Ok(())
    }

    /// Runs `f` inside a savepoint nested in this transaction.
    ///
    /// The callback receives a reference to this transaction for executing
    /// queries. If the callback returns `Ok`, the savepoint is released.
    /// If it returns `Err`, the savepoint is rolled back.
    /// The outer transaction is unaffected either way.
    ///
    /// Savepoints can be nested. Each level gets its own savepoint name.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use drizzle::sqlite::prelude::*;
    /// # use drizzle::sqlite::libsql::Drizzle;
    /// # use drizzle::sqlite::TransactionConfig;
    /// # #[SQLiteTable]
    /// # struct User {
    /// #     #[column(PRIMARY, AUTOINCREMENT)]
    /// #     id: i32,
    /// #     name: String,
    /// # }
    /// # #[derive(SQLiteSchema)]
    /// # struct AppSchema { user: User }
    /// # async fn example(db: &Drizzle<AppSchema>, user: User) -> drizzle::Result<()> {
    /// db.transaction(TransactionConfig::Deferred, async |tx| {
    ///     tx.insert(user).values([InsertUser::new("Alice")]).execute().await?;
    ///
    ///     let _ = tx.savepoint(async |stx| {
    ///         stx.insert(user).values([InsertUser::new("Bad")]).execute().await?;
    ///         Err::<(), _>(drizzle::error::DrizzleError::Other("oops".into()))
    ///     }).await;
    ///
    ///     // Alice is still there
    ///     let users: Vec<SelectUser> = tx.select(()).from(user).all().await?;
    ///     assert_eq!(users.len(), 1);
    ///     Ok(())
    /// }).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or an error when `SAVEPOINT`, `RELEASE`, or
    /// `ROLLBACK TO` fails. When cleanup after an `Err` also fails, both
    /// errors are reported together.
    pub async fn savepoint<F, R>(&self, f: F) -> drizzle_core::error::Result<R>
    where
        F: AsyncFnOnce(&Self) -> drizzle_core::error::Result<R>,
    {
        async_savepoint(
            &self.savepoints,
            |sql| async move { self.execute_raw(&sql).await },
            f(self),
        )
        .await
    }

    crate::builder::attached::start_methods! {
        (sqlite, drizzle_sqlite, SQLiteValue, SQLiteSchemaType); &'db Self; [&'db self] self
    }

    crate::builder::run::statement_methods! {
        async SQLiteValue, for<'r> &'r Row;
        execute;
        all;
        /// Rows are fetched one at a time: call `next().await` on the result, or
        /// `collect().await` to gather them.
        rows;
        /// Rows after the first are ignored; add `.limit(1)` to a query that could
        /// match many.
        get;
    }

    crate::builder::sqlite::common::sqlite_pragma_method!(transaction [async] [.await]);

    /// Commits the transaction.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError`] if the commit call to the database fails.
    pub(crate) async fn commit(self) -> Result<(), DrizzleError> {
        if let Err(error) = self.savepoints.ensure_usable() {
            self.tx.rollback().await?;
            return Err(error);
        }
        Ok(self.tx.commit().await?)
    }

    /// Rolls back the transaction.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError`] if the rollback call to the database fails.
    pub(crate) async fn rollback(self) -> Result<(), DrizzleError> {
        Ok(self.tx.rollback().await?)
    }
}

impl<Schema> run::Runner for Transaction<Schema> {
    fn conn(&self) -> drizzle_core::error::Result<&libsql::Connection> {
        self.savepoints.ensure_usable()?;
        Ok(&self.tx)
    }

    fn cache(&self) -> Option<&crate::builder::sqlite::common::LibsqlStatementCache> {
        None
    }
}

crate::builder::run::query_methods! {
    async impl[] TransactionBuilder<'_>, for<'r> &'r Row;
    execute;
    all;
    /// Rows are fetched one at a time: call `next().await` on the result, or
    /// `collect().await` to gather them.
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
    /// handle's `query`. It sees the transaction's uncommitted writes. Unlike the
    /// database handle's relational queries, statements are not cached — a
    /// transaction is short-lived by design.
    pub fn query<'a, T>(&self, _table: T) -> common::DrizzleQueryBuilder<'_, 'a, &Self, Schema, T>
    where
        T: drizzle_core::query::QueryTable,
    {
        common::DrizzleQueryBuilder::new(self)
    }
}

impl<Schema> crate::builder::prepared::Prepares for &Transaction<Schema> {
    type PreparedDriver = ::libsql::Connection;
}

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    async impl[Schema] SQLiteValue<'q>, &'db Transaction<Schema>, for<'r> &'r Row
}
