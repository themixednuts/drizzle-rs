//! Async `SQLite` driver using [`libsql`].
//!
//! # Quick start
//!
//! ```no_run
//! use drizzle::sqlite::prelude::*;
//! use drizzle::sqlite::libsql::Drizzle;
//! use libsql::Builder;
//!
//! #[SQLiteTable]
//! struct User {
//!     #[column(primary)]
//!     id: i32,
//!     name: String,
//! }
//!
//! #[derive(SQLiteSchema)]
//! struct AppSchema {
//!     user: User,
//! }
//!
//! #[tokio::main]
//! async fn main() -> drizzle::Result<()> {
//!     let db_builder = Builder::new_local(":memory:").build().await?;
//!     let conn = db_builder.connect()?;
//!     let (db, AppSchema { user }) = Drizzle::new(conn);
//!     db.create().await?;
//!
//!     // Insert
//!     db.insert(user).values([InsertUser::new("Alice")]).execute().await?;
//!
//!     // Select
//!     let users: Vec<SelectUser> = db.select(()).from(user).all().await?;
//!
//!     Ok(())
//! }
//! ```
//!
//! # Transactions
//!
//! Return `Ok(value)` to commit, `Err(...)` to rollback.
//!
//! ```no_run
//! # use drizzle::sqlite::prelude::*;
//! # use drizzle::sqlite::libsql::Drizzle;
//! use drizzle::sqlite::TransactionConfig;
//! # #[SQLiteTable]
//! # struct User {
//! #     #[column(PRIMARY, AUTOINCREMENT)]
//! #     id: i32,
//! #     name: String,
//! # }
//! # #[derive(SQLiteSchema)]
//! # struct AppSchema { user: User }
//! # async fn example(db: &Drizzle<AppSchema>, user: User) -> drizzle::Result<()> {
//!
//! let count = db.transaction(TransactionConfig::Deferred, async |tx| {
//!     tx.insert(user).values([InsertUser::new("Alice")]).execute().await?;
//!     let users: Vec<SelectUser> = tx.select(()).from(user).all().await?;
//!     Ok(users.len())
//! }).await?;
//! # let _: usize = count;
//! # Ok(())
//! # }
//! ```
//!
//! # Savepoints
//!
//! Savepoints nest inside transactions. A failed savepoint rolls back
//! without aborting the outer transaction.
//!
//! ```no_run
//! # use drizzle::sqlite::prelude::*;
//! # use drizzle::sqlite::libsql::Drizzle;
//! # use drizzle::sqlite::TransactionConfig;
//! # #[SQLiteTable]
//! # struct User {
//! #     #[column(PRIMARY, AUTOINCREMENT)]
//! #     id: i32,
//! #     name: String,
//! # }
//! # #[derive(SQLiteSchema)]
//! # struct AppSchema { user: User }
//! # async fn example(db: &Drizzle<AppSchema>, user: User) -> drizzle::Result<()> {
//! db.transaction(TransactionConfig::Deferred, async |tx| {
//!     tx.insert(user).values([InsertUser::new("Alice")]).execute().await?;
//!
//!     // This savepoint fails, so only its changes roll back.
//!     let _ = tx.savepoint(async |stx| {
//!         stx.insert(user).values([InsertUser::new("Bad")]).execute().await?;
//!         Err::<(), _>(drizzle::error::DrizzleError::Other("oops".into()))
//!     }).await;
//!
//!     let users: Vec<SelectUser> = tx.select(()).from(user).all().await?;
//!     assert_eq!(users.len(), 1); // only Alice
//!     Ok(())
//! }).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Statement caching
//!
//! The connection runner carries a single-slot statement cache: it holds the
//! most recently used [`libsql::Statement`] and reuses it when the next query
//! renders the same SQL. That shape suits the loop-over-one-query pattern
//! without pinning statements for every query a connection has ever seen.
//!
//! Transactions are **not** cached — they run through `Transaction::query` /
//! `execute`, which prepare per call. For a local database file that follows
//! the same economics as the [`rusqlite`](crate::sqlite::rusqlite) driver,
//! where caching measured net-neutral, so the machinery has not been added on
//! spec. That reasoning does not obviously carry to a remote or
//! embedded-replica database, where preparing can cost a round trip; if you
//! run write-heavy transactions against a remote libsql, measure before
//! assuming this is free.

pub(crate) mod prepared;

use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_core::prepared::prepare_render;
use drizzle_core::traits::ToSQL;
use libsql::{Connection, Row};

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{self, QueryBuilder},
    values::SQLiteValue,
};

crate::drizzle_prepare_impl!();

use crate::builder::sqlite::common;
use crate::builder::sqlite::rows::LibsqlRows as Rows;
use crate::transaction::sqlite::libsql::Transaction;

/// The libsql database handle: a [`libsql::Connection`] plus the schema's table handles.
///
/// Create it with `Drizzle::new(conn)`, then build queries with
/// `select`, `insert`, `update`, and `delete`.
pub type Drizzle<Schema = ()> = common::Drizzle<Connection, Schema>;
/// A query attached to a [`Drizzle`] handle, ready to run with `.execute()`,
/// `.all()`, `.get()`, or `.rows()`.
pub type DrizzleBuilder<'a, Schema, Builder, State> =
    common::DrizzleBuilder<'a, common::Drizzle<Connection, Schema>, Schema, Builder, State>;

/// Runs a prepared statement and returns the number of rows it changed.
///
/// A statement with a `RETURNING` clause returns rows, which libsql's
/// `execute` rejects after SQLite has already applied the change. It is
/// stepped to completion instead; the rows it returned are the rows it
/// changed.
pub(crate) async fn run_statement(
    statement: &libsql::Statement,
    params: Vec<libsql::Value>,
) -> libsql::Result<u64> {
    if statement.column_count() == 0 {
        return statement
            .execute(params)
            .await
            .map(|changed| changed as u64);
    }
    let mut rows = statement.query(params).await?;
    let mut changed = 0;
    while rows.next().await?.is_some() {
        changed += 1;
    }
    Ok(changed)
}

/// Runs `sql` on a connection or transaction and returns the number of rows
/// it changed; see [`run_statement`].
pub(crate) async fn execute_sql(
    conn: &Connection,
    sql: &str,
    params: Vec<libsql::Value>,
    returns_rows: bool,
) -> libsql::Result<u64> {
    if returns_rows || common::is_pragma(sql) {
        run_statement(&conn.prepare(sql).await?, params).await
    } else {
        conn.execute(sql, params).await
    }
}

impl common::LibsqlStatementCache {
    async fn statement(
        &self,
        conn: &Connection,
        sql: &str,
    ) -> libsql::Result<common::LibsqlCachedStatement> {
        if let Some(cached) = self.take(sql) {
            cached.statement.reset();
            return Ok(cached);
        }

        let statement = conn.prepare(sql).await?;
        Ok(common::LibsqlCachedStatement {
            sql: sql.into(),
            statement,
        })
    }

    async fn execute(
        &self,
        conn: &Connection,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> libsql::Result<u64> {
        let cached = self.statement(conn, sql).await?;
        let changed = run_statement(&cached.statement, params).await?;
        self.store(cached);
        Ok(changed)
    }

    async fn query(
        &self,
        conn: &Connection,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> libsql::Result<(::libsql::Rows, common::LibsqlCachedStatement)> {
        let cached = self.statement(conn, sql).await?;
        let rows = cached.statement.query(params).await?;
        Ok((rows, cached))
    }
}

impl<Schema> common::Drizzle<Connection, Schema> {
    /// Runs any SQL value, such as a raw [`sql!`](crate::sql) fragment, and
    /// returns the number of rows it changed.
    ///
    /// Prefer the builder's own `.execute()`. This method takes anything that
    /// renders to SQL, so it skips the builder's compile-time checks.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement.
    pub async fn execute<'a, T>(
        &'a self,
        query: T,
    ) -> Result<u64, drizzle_core::error::DrizzleError>
    where
        T: ToSQL<'a, SQLiteValue<'a>>,
    {
        let query = query.to_sql();
        let (sql, params) = query.build();
        drizzle_core::drizzle_trace_query!(&sql, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();

        self.libsql_statement_cache
            .execute(&self.conn, &sql, driver_params)
            .await
            .map_err(drizzle_core::error::DrizzleError::from)
            .with_query(|| QueryContext::new(&sql, &params))
    }

    crate::builder::sqlite::common::sqlite_pragma_method!(handle [async], |this, sql| match this.rows::<_, drizzle_sqlite::pragma::PragmaRow>(sql).await { Ok(rows) => rows.collect().await, Err(error) => Err(error) });

    /// Runs any SQL value and collects its rows into `C` (for example
    /// `Vec<R>`).
    ///
    /// Each row is decoded with `R: TryFrom<&Row>`, which the generated
    /// `Select*` models and `SQLiteFromRow` types implement. Prefer the
    /// builder's own `.all()`: this method skips its compile-time scope and
    /// `NULL` checks.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the query, or when a
    /// row cannot be decoded into `R`.
    pub async fn all<'a, T, R, C>(&'a self, query: T) -> drizzle_core::error::Result<C>
    where
        R: for<'r> TryFrom<&'r Row>,
        for<'r> <R as TryFrom<&'r Row>>::Error: Into<DrizzleError>,
        T: ToSQL<'a, SQLiteValue<'a>>,
        C: Default + Extend<R>,
    {
        let sql = query.to_sql();
        let (sql_str, params) = sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();

        let (mut rows, cached) = self
            .libsql_statement_cache
            .query(&self.conn, &sql_str, driver_params)
            .await
            .map_err(DrizzleError::from)
            .with_query(|| QueryContext::new(&sql_str, &params))?;

        let mut out = C::default();
        while let Some(row) = rows
            .next()
            .await
            .map_err(DrizzleError::from)
            .with_query(|| QueryContext::new(&sql_str, &params))?
        {
            out.extend(core::iter::once(R::try_from(&row).map_err(Into::into)?));
        }
        drop(rows);
        self.libsql_statement_cache.store(cached);
        Ok(out)
    }

    /// Runs any SQL value and returns its rows decoded into `R`.
    ///
    /// Rows are fetched lazily: call `next().await` on the result, or
    /// `collect().await` to gather them. Like [`all`](Self::all), this skips
    /// the builder's compile-time checks.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the query.
    pub async fn rows<'a, T, R>(&'a self, query: T) -> drizzle_core::error::Result<Rows<R>>
    where
        R: for<'r> TryFrom<&'r Row>,
        for<'r> <R as TryFrom<&'r Row>>::Error: Into<DrizzleError>,
        T: ToSQL<'a, SQLiteValue<'a>>,
    {
        let sql = query.to_sql();
        let (sql_str, params) = sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();

        let rows = self
            .conn
            .query(&sql_str, driver_params)
            .await
            .map_err(DrizzleError::from)
            .with_query(|| QueryContext::new(&sql_str, &params))?;

        Ok(Rows::new(rows))
    }

    /// Runs any SQL value and decodes its first row into `R`.
    ///
    /// Like [`all`](Self::all), this skips the builder's compile-time checks.
    ///
    /// Returns `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run
    /// the query or the row cannot be decoded into `R`.
    pub async fn get<'a, T, R>(&'a self, query: T) -> drizzle_core::error::Result<Option<R>>
    where
        R: for<'r> TryFrom<&'r Row>,
        for<'r> <R as TryFrom<&'r Row>>::Error: Into<DrizzleError>,
        T: ToSQL<'a, SQLiteValue<'a>>,
    {
        let sql = query.to_sql();
        let (sql_str, params) = sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();

        let (mut rows, cached) = self
            .libsql_statement_cache
            .query(&self.conn, &sql_str, driver_params)
            .await
            .map_err(DrizzleError::from)
            .with_query(|| QueryContext::new(&sql_str, &params))?;

        let result = rows
            .next()
            .await
            .map_err(DrizzleError::from)
            .with_query(|| QueryContext::new(&sql_str, &params))?
            .map(|row| R::try_from(&row).map_err(Into::into))
            .transpose();
        drop(rows);
        if result.is_ok() {
            self.libsql_statement_cache.store(cached);
        }
        result
    }

    /// Runs the async closure `f` inside a transaction and returns its value.
    ///
    /// The transaction commits when `f` returns `Ok` and rolls back when it
    /// returns `Err`. `config` picks the SQLite mode (`DEFERRED`,
    /// `IMMEDIATE`, or `EXCLUSIVE`). Unlike the rusqlite driver, this takes
    /// `&self`.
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
    /// let count = db.transaction(TransactionConfig::Deferred, async |tx| {
    ///     tx.insert(user).values([InsertUser::new("Alice")]).execute().await?;
    ///     let users: Vec<SelectUser> = tx.select(()).from(user).all().await?;
    ///     Ok(users.len())
    /// }).await?;
    /// # let _: usize = count;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or an error when `BEGIN`, `COMMIT`, or
    /// `ROLLBACK` fails. When the rollback after an `Err` also fails, both
    /// errors are reported together.
    pub async fn transaction<F, R>(
        &self,
        config: drizzle_sqlite::TransactionConfig,
        f: F,
    ) -> drizzle_core::error::Result<R>
    where
        Schema: Copy,
        F: AsyncFnOnce(&Transaction<Schema>) -> Result<R, DrizzleError>,
    {
        let transaction = self.start(config).await?;

        let result = f(&transaction).await;
        match result {
            Ok(val) => {
                drizzle_core::drizzle_trace_tx!("commit", "sqlite.libsql");
                transaction.commit().await?;
                Ok(val)
            }
            Err(e) => {
                drizzle_core::drizzle_trace_tx!("rollback", "sqlite.libsql");
                // Report the callback's error, with a failed rollback attached.
                match transaction.rollback().await {
                    Ok(()) => Err(e),
                    Err(rollback) => Err(crate::transaction::savepoint::cleanup_error(
                        "transaction",
                        e,
                        "rollback",
                        rollback,
                    )),
                }
            }
        }
    }

    async fn start(
        &self,
        config: drizzle_sqlite::TransactionConfig,
    ) -> drizzle_core::error::Result<Transaction<Schema>>
    where
        Schema: Copy,
    {
        drizzle_core::drizzle_trace_tx!("begin", "sqlite.libsql");
        let tx = self.conn.transaction_with_behavior(config.into()).await?;
        Ok(Transaction::new(tx, config, self.schema))
    }
}

impl<Schema> Drizzle<Schema>
where
    Schema: drizzle_core::traits::SQLSchemaImpl + Default,
{
    /// Creates every table, index, and view in the schema.
    ///
    /// Useful for tests and throwaway databases; use `migrate` to evolve a
    /// real one.
    ///
    /// # Errors
    ///
    /// Returns an error when the database rejects one of the statements.
    pub async fn create(&self) -> drizzle_core::error::Result<()> {
        let schema = Schema::default();
        let statements: Vec<_> = schema.create_statements()?.collect();
        if !statements.is_empty() {
            let batch_sql = statements.join(";");
            self.conn.execute_batch(&batch_sql).await?;
        }
        Ok(())
    }
}

impl<Schema> common::Drizzle<Connection, Schema> {
    /// Applies the migrations that have not run yet.
    ///
    /// Creates the tracking table if needed, then runs every pending migration
    /// and records it, all in one immediate transaction. An interrupted run
    /// rolls back completely and leaves nothing to clean up.
    ///
    /// # Errors
    ///
    /// Returns an error when a migration statement fails (the whole run is
    /// rolled back), or when the tracking table holds an unfinished ("dirty")
    /// row left by an interrupted runner. Use
    /// [`migrate_with_repair`](Self::migrate_with_repair) for that case.
    pub async fn migrate(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
        self.migrate_inner(migrations, tracking, false).await
    }

    /// Finishes any interrupted migration, then applies pending ones like
    /// [`migrate`](Self::migrate).
    ///
    /// For each "dirty" migration (tracking row present, `applied_at` `NULL`),
    /// each statement is checked against `sqlite_master`: a `CREATE` whose
    /// object already exists with the same definition is skipped, and the
    /// rest run.
    ///
    /// # Errors
    ///
    /// Returns an error listing what needs manual attention when a statement
    /// cannot be proven applied or not applied, and for the same failures as
    /// [`migrate`](Self::migrate).
    pub async fn migrate_with_repair(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
        self.migrate_inner(migrations, tracking, true).await
    }

    async fn migrate_inner(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
        repair: bool,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
        let set = drizzle_migrations::Migrations::with_tracking(
            migrations.to_vec(),
            drizzle_types::Dialect::SQLite,
            tracking,
        );

        ensure_sqlite_migration_table(&self.conn, &set).await?;
        let applied_before_transaction = load_applied_migration_names(&self.conn, &set).await?;
        let suspends_foreign_keys = set
            .pending(&applied_before_transaction)
            .map(|migration| migration.sqlite_execution())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| DrizzleError::Other(error.to_string().into()))?
            .iter()
            .any(|execution| execution.suspends_foreign_keys());
        let foreign_keys_were_enabled = sqlite_foreign_keys_enabled(&self.conn).await?;
        let suspend_foreign_keys = suspends_foreign_keys && foreign_keys_were_enabled;
        if suspend_foreign_keys && let Err(error) = set_sqlite_foreign_keys(&self.conn, false).await
        {
            let restore = set_sqlite_foreign_keys(&self.conn, true).await;
            return super::finish_foreign_key_scope(Err(error), restore);
        }

        let result =
            run_migration_transaction(&self.conn, &set, repair, suspends_foreign_keys).await;
        let restore = if suspend_foreign_keys {
            set_sqlite_foreign_keys(&self.conn, true).await
        } else {
            Ok(())
        };
        super::finish_foreign_key_scope(result, restore)
    }
}

async fn load_applied_migration_names(
    conn: &libsql::Connection,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<Vec<String>> {
    let mut rows = conn
        .query(&set.applied_names_sql(), ())
        .await
        .map_err(DrizzleError::from)?;
    let mut applied_names = Vec::new();
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        applied_names.push(row.get::<String>(0).map_err(DrizzleError::from)?);
    }
    Ok(applied_names)
}

async fn set_sqlite_foreign_keys(
    conn: &libsql::Connection,
    enabled: bool,
) -> drizzle_core::error::Result<()> {
    conn.execute(
        if enabled {
            "PRAGMA foreign_keys=ON"
        } else {
            "PRAGMA foreign_keys=OFF"
        },
        (),
    )
    .await
    .map_err(DrizzleError::from)?;
    if sqlite_foreign_keys_enabled(conn).await? != enabled {
        return Err(DrizzleError::Other(
            format!(
                "SQLite refused to set foreign_keys={} outside the migration transaction",
                if enabled { "ON" } else { "OFF" }
            )
            .into(),
        ));
    }
    Ok(())
}

async fn sqlite_foreign_keys_enabled(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<bool> {
    Ok(query_i64(conn, "PRAGMA foreign_keys").await? != 0)
}

/// Runs `sql` and reads the integer in its first row and column.
async fn query_i64(conn: &libsql::Connection, sql: &str) -> drizzle_core::error::Result<i64> {
    let mut rows = conn.query(sql, ()).await.map_err(DrizzleError::from)?;
    let row = rows
        .next()
        .await
        .map_err(DrizzleError::from)?
        .ok_or_else(|| DrizzleError::Other(format!("`{sql}` returned no row").into()))?;
    row.get::<i64>(0).map_err(DrizzleError::from)
}

async fn run_migration_transaction(
    conn: &libsql::Connection,
    set: &drizzle_migrations::Migrations,
    repair: bool,
    verify_foreign_keys: bool,
) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
    let tx = conn
        .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
        .await
        .map_err(DrizzleError::from)?;

    let result = async {
        let mut applied = repair_dirty_migrations(&tx, set, repair).await?;

        let mut rows = tx
            .query(&set.applied_names_sql(), ())
            .await
            .map_err(DrizzleError::from)?;

        let mut applied_names: Vec<String> = Vec::new();
        while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
            applied_names.push(row.get::<String>(0).map_err(DrizzleError::from)?);
        }

        let pending: Vec<_> = set.pending(&applied_names).collect();

        if pending.is_empty() && applied.is_empty() {
            return Ok(drizzle_migrations::MigrateOutcome::UpToDate);
        }

        for migration in &pending {
            let execution = migration
                .sqlite_execution()
                .map_err(|error| DrizzleError::Other(error.to_string().into()))?;
            run_sqlite_statements(&tx, execution).await?;
            tx.execute(&set.record_migration_sql(migration), ())
                .await
                .map_err(DrizzleError::from)?;
            applied.push(migration.tag().to_string());
        }

        Ok(drizzle_migrations::MigrateOutcome::Applied { tags: applied })
    }
    .await;

    match result {
        Ok(outcome) => {
            if verify_foreign_keys && let Err(error) = verify_sqlite_foreign_keys(&tx).await {
                tx.rollback().await.ok();
                return Err(error);
            }
            tx.commit().await.map_err(DrizzleError::from)?;
            Ok(outcome)
        }
        Err(error) => {
            tx.rollback().await.ok();
            Err(error)
        }
    }
}

/// Runs a migration's statements in the open transaction, keeping the
/// triggers its table rebuilds would lose.
async fn run_sqlite_statements(
    conn: &libsql::Connection,
    execution: drizzle_migrations::SqliteMigrationExecution<'_>,
) -> drizzle_core::error::Result<()> {
    let guard = execution.trigger_guard();
    let mut restores = Vec::new();
    for (index, statement) in execution.statements().enumerate() {
        if let Some(guard) = guard.as_ref().filter(|guard| guard.index() == index) {
            let saved = guard.save(&live_triggers(conn).await?);
            for statement in &saved.drops {
                conn.execute(statement, ())
                    .await
                    .map_err(DrizzleError::from)?;
            }
            restores = saved.restores;
        }
        if !statement.trim().is_empty() {
            conn.execute(statement, ())
                .await
                .map_err(DrizzleError::from)?;
        }
    }
    for statement in &restores {
        conn.execute(statement, ())
            .await
            .map_err(DrizzleError::from)?;
    }
    Ok(())
}

async fn live_triggers(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<Vec<drizzle_migrations::sqlite::triggers::LiveTrigger>> {
    let mut rows = conn
        .query(drizzle_migrations::sqlite::triggers::TRIGGERS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    let mut triggers = Vec::new();
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        triggers.push(drizzle_migrations::sqlite::triggers::LiveTrigger {
            name: row.get::<String>(0).map_err(DrizzleError::from)?,
            table: row.get::<String>(1).map_err(DrizzleError::from)?,
            sql: row.get::<String>(2).map_err(DrizzleError::from)?,
        });
    }
    Ok(triggers)
}

async fn verify_sqlite_foreign_keys(conn: &libsql::Connection) -> drizzle_core::error::Result<()> {
    let mut rows = conn
        .query("PRAGMA foreign_key_check", ())
        .await
        .map_err(DrizzleError::from)?;
    if rows.next().await.map_err(DrizzleError::from)?.is_some() {
        return Err(DrizzleError::Other(
            "SQLite foreign_key_check failed after migration rebuild".into(),
        ));
    }
    Ok(())
}

/// Read `sqlite_master` into a repair [`Catalog`](drizzle_migrations::repair::Catalog).
async fn introspect_catalog(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<drizzle_migrations::repair::Catalog> {
    let mut rows = conn
        .query(drizzle_migrations::repair::sqlite::OBJECTS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;

    let mut master_rows = Vec::new();
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        master_rows.push((
            row.get::<String>(0).map_err(DrizzleError::from)?,
            row.get::<String>(1).map_err(DrizzleError::from)?,
            row.get::<Option<String>>(2).ok().flatten(),
        ));
    }
    Ok(drizzle_migrations::repair::sqlite::catalog(&master_rows))
}

/// Reject or reconcile interrupted migrations. Returns the repaired tags.
async fn repair_dirty_migrations(
    conn: &libsql::Connection,
    set: &drizzle_migrations::Migrations,
    repair: bool,
) -> drizzle_core::error::Result<Vec<String>> {
    let mut rows = conn
        .query(&set.dirty_names_sql(), ())
        .await
        .map_err(DrizzleError::from)?;
    let mut dirty: Vec<String> = Vec::new();
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        dirty.push(row.get::<String>(0).map_err(DrizzleError::from)?);
    }

    if dirty.is_empty() {
        return Ok(Vec::new());
    }

    let migrator_error =
        |error: drizzle_migrations::MigratorError| DrizzleError::Other(error.to_string().into());

    if !repair {
        return Err(migrator_error(
            set.interrupted_migration_error(&dirty)
                .expect("dirty list is non-empty"),
        ));
    }
    super::reject_unsafe_dirty_rebuild_repair(set, &dirty)?;

    let table_ident = set.table_ident_sql();
    let mut repaired = Vec::new();
    for migration in set
        .resolve_dirty_migrations(&dirty)
        .map_err(migrator_error)?
    {
        let catalog = introspect_catalog(conn).await?;
        let plan =
            drizzle_migrations::repair::plan(drizzle_types::Dialect::SQLite, migration, &catalog);
        for statement in plan.into_executable(&table_ident).map_err(migrator_error)? {
            conn.execute(&statement, ())
                .await
                .map_err(DrizzleError::from)?;
        }
        conn.execute(&set.record_migration_finished_sql(migration), ())
            .await
            .map_err(DrizzleError::from)?;
        repaired.push(migration.tag().to_string());
    }

    Ok(repaired)
}

async fn ensure_sqlite_migration_table(
    conn: &libsql::Connection,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<()> {
    conn.execute(&set.create_table_sql(), ()).await?;

    let table_name = set.table_name().replace('\'', "''");
    let pragma_sql = format!("SELECT name FROM pragma_table_info('{table_name}')");
    let mut rows = conn.query(&pragma_sql, ()).await?;
    let mut has_name = false;
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        if let Ok(name) = row.get::<String>(0)
            && name == "name"
        {
            has_name = true;
            break;
        }
    }
    if has_name {
        return Ok(());
    }

    let mut rows = conn
        .query(
            &format!(
                "SELECT id, hash, created_at FROM {} ORDER BY id ASC",
                set.table_ident_sql()
            ),
            (),
        )
        .await?;
    let mut applied = Vec::new();
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        applied.push(drizzle_migrations::AppliedMigrationMetadata {
            id: row.get::<Option<i64>>(0).ok().flatten(),
            hash: row.get::<String>(1).map_err(DrizzleError::from)?,
            created_at: row.get::<i64>(2).map_err(DrizzleError::from)?,
        });
    }

    let matched = drizzle_migrations::match_applied_migration_metadata(set.all(), &applied)
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;

    let tx = conn.transaction().await.map_err(DrizzleError::from)?;
    tx.execute(
        &format!(
            "ALTER TABLE {} ADD COLUMN \"name\" text",
            set.table_ident_sql()
        ),
        (),
    )
    .await
    .map_err(DrizzleError::from)?;
    tx.execute(
        &format!(
            "ALTER TABLE {} ADD COLUMN \"applied_at\" TEXT",
            set.table_ident_sql()
        ),
        (),
    )
    .await
    .map_err(DrizzleError::from)?;

    for row in matched {
        tx.execute(&set.backfill_migration_metadata_sql(&row), ())
            .await
            .map_err(DrizzleError::from)?;
    }

    tx.commit().await.map_err(DrizzleError::from)?;
    Ok(())
}

async fn libsql_introspect_query_tables(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<Vec<(String, Option<String>)>> {
    use drizzle_migrations::sqlite::introspect::queries;

    let mut tables_rows = conn
        .query(queries::TABLES_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;

    let mut tables: Vec<(String, Option<String>)> = Vec::new();
    while let Some(row) = tables_rows.next().await.map_err(DrizzleError::from)? {
        let name: String = row.get(0).map_err(DrizzleError::from)?;
        let sql: Option<String> = row.get(1).ok();
        tables.push((name, sql));
    }
    Ok(tables)
}

async fn libsql_introspect_query_columns(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<Vec<drizzle_migrations::sqlite::introspect::RawColumnInfo>> {
    use drizzle_migrations::sqlite::introspect::{RawColumnInfo, queries};

    let mut columns_rows = conn
        .query(queries::COLUMNS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;

    let mut raw_columns: Vec<RawColumnInfo> = Vec::new();
    while let Some(row) = columns_rows.next().await.map_err(DrizzleError::from)? {
        raw_columns.push(RawColumnInfo {
            table: row.get(0).map_err(DrizzleError::from)?,
            cid: row.get(1).map_err(DrizzleError::from)?,
            name: row.get(2).map_err(DrizzleError::from)?,
            column_type: row.get(3).map_err(DrizzleError::from)?,
            not_null: row.get::<i32>(4).map_err(DrizzleError::from)? != 0,
            default_value: row.get(5).ok(),
            pk: row.get(6).map_err(DrizzleError::from)?,
            hidden: row.get(7).map_err(DrizzleError::from)?,
            sql: row.get(8).ok(),
        });
    }
    Ok(raw_columns)
}

async fn libsql_introspect_query_indexes_and_fks(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<(
    Vec<drizzle_migrations::sqlite::introspect::RawIndexInfo>,
    Vec<drizzle_migrations::sqlite::introspect::RawIndexColumn>,
    Vec<drizzle_migrations::sqlite::introspect::RawForeignKey>,
)> {
    use drizzle_migrations::sqlite::introspect::{
        RawForeignKey, RawIndexColumn, RawIndexInfo, queries,
    };

    let mut all_indexes = Vec::<RawIndexInfo>::new();
    let mut index_rows = conn
        .query(queries::INDEXES_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    while let Some(row) = index_rows.next().await.map_err(DrizzleError::from)? {
        all_indexes.push(RawIndexInfo {
            table: row.get(0).map_err(DrizzleError::from)?,
            name: row.get(1).map_err(DrizzleError::from)?,
            unique: row.get::<i32>(2).map_err(DrizzleError::from)? != 0,
            origin: row.get(3).map_err(DrizzleError::from)?,
            partial: row.get::<i32>(4).map_err(DrizzleError::from)? != 0,
        });
    }

    let mut all_index_columns = Vec::<RawIndexColumn>::new();
    let mut column_rows = conn
        .query(queries::INDEX_COLUMNS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    while let Some(row) = column_rows.next().await.map_err(DrizzleError::from)? {
        all_index_columns.push(RawIndexColumn {
            index_name: row.get(0).map_err(DrizzleError::from)?,
            seqno: row.get(1).map_err(DrizzleError::from)?,
            cid: row.get(2).map_err(DrizzleError::from)?,
            name: row.get(3).ok(),
            desc: row.get::<i32>(4).map_err(DrizzleError::from)? != 0,
            coll: row.get(5).map_err(DrizzleError::from)?,
            key: row.get::<i32>(6).map_err(DrizzleError::from)? != 0,
        });
    }

    let mut all_fks = Vec::<RawForeignKey>::new();
    let mut foreign_key_rows = conn
        .query(queries::FOREIGN_KEYS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    while let Some(row) = foreign_key_rows.next().await.map_err(DrizzleError::from)? {
        all_fks.push(RawForeignKey {
            table: row.get(0).map_err(DrizzleError::from)?,
            id: row.get(1).map_err(DrizzleError::from)?,
            seq: row.get(2).map_err(DrizzleError::from)?,
            to_table: row.get(3).map_err(DrizzleError::from)?,
            from_column: row.get(4).map_err(DrizzleError::from)?,
            to_column: row.get(5).map_err(DrizzleError::from)?,
            on_update: row.get(6).map_err(DrizzleError::from)?,
            on_delete: row.get(7).map_err(DrizzleError::from)?,
            r#match: row.get(8).map_err(DrizzleError::from)?,
        });
    }

    Ok((all_indexes, all_index_columns, all_fks))
}

async fn libsql_introspect_query_views(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<Vec<drizzle_migrations::sqlite::introspect::RawViewInfo>> {
    use drizzle_migrations::sqlite::introspect::{RawViewInfo, queries};

    let mut all_views: Vec<RawViewInfo> = Vec::new();
    let mut views_rows = conn
        .query(queries::VIEWS_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    while let Some(row) = views_rows.next().await.map_err(DrizzleError::from)? {
        let name: String = row.get(0).map_err(DrizzleError::from)?;
        let sql: String = row.get(1).map_err(DrizzleError::from)?;
        all_views.push(RawViewInfo { name, sql });
    }
    Ok(all_views)
}

async fn libsql_introspect_query_index_sql(
    conn: &libsql::Connection,
) -> drizzle_core::error::Result<Vec<(String, String)>> {
    use drizzle_migrations::sqlite::introspect::queries;

    let mut index_sql = Vec::new();
    let mut rows = conn
        .query(queries::INDEX_SQL_QUERY, ())
        .await
        .map_err(DrizzleError::from)?;
    while let Some(row) = rows.next().await.map_err(DrizzleError::from)? {
        let name: String = row.get(0).map_err(DrizzleError::from)?;
        let sql: String = row.get(1).map_err(DrizzleError::from)?;
        index_sql.push((name, sql));
    }
    Ok(index_sql)
}

impl<Schema> common::Drizzle<Connection, Schema> {
    /// Reads the live database's schema into a
    /// [`Snapshot`](drizzle_migrations::schema::Snapshot).
    ///
    /// # Errors
    ///
    /// Returns an error when one of the catalog queries fails.
    pub async fn introspect(
        &self,
    ) -> drizzle_core::error::Result<drizzle_migrations::schema::Snapshot> {
        let tables = libsql_introspect_query_tables(&self.conn).await?;
        let raw_columns = libsql_introspect_query_columns(&self.conn).await?;
        let (all_indexes, all_index_columns, all_fks) =
            libsql_introspect_query_indexes_and_fks(&self.conn).await?;
        let all_views = libsql_introspect_query_views(&self.conn).await?;
        let index_sql = libsql_introspect_query_index_sql(&self.conn).await?;

        let ddl = drizzle_migrations::sqlite::introspect::assemble_ddl(
            drizzle_migrations::sqlite::introspect::RawIntrospection {
                tables,
                columns: raw_columns,
                indexes: all_indexes,
                index_columns: all_index_columns,
                foreign_keys: all_fks,
                views: all_views,
                index_sql,
            },
        );

        let mut snapshot = drizzle_migrations::sqlite::SQLiteSnapshot::new();
        for entity in ddl.to_entities() {
            snapshot.add_entity(entity);
        }

        Ok(drizzle_migrations::schema::Snapshot::Sqlite(snapshot))
    }

    /// Changes the live database to match `schema`, without migration files.
    ///
    /// Introspects the database, diffs it against `schema`, and runs the
    /// resulting statements. Does nothing when they already match. Meant for
    /// local development: nothing is recorded in the migration tracking
    /// table.
    ///
    /// When a table or column may have been renamed, `push` fails rather
    /// than guess, and the error gives the hint for each answer;
    /// pass the answers to [`push_with`](Self::push_with).
    ///
    /// A push that would drop a table or column holding rows fails and
    /// applies nothing, the way drizzle-kit's push stops to ask; dropping an
    /// empty one goes ahead.
    ///
    /// # Errors
    ///
    /// Returns an error when introspection or diffing fails, or when a
    /// statement fails.
    pub async fn push<S: drizzle_migrations::Schema>(
        &self,
        schema: &S,
    ) -> drizzle_core::error::Result<()> {
        self.push_with(schema, &drizzle_migrations::RenameHints::new())
            .await
    }

    /// [`push`](Self::push), with answers to its rename-or-create questions.
    ///
    /// # Errors
    ///
    /// Same as [`push`](Self::push).
    pub async fn push_with<S: drizzle_migrations::Schema>(
        &self,
        schema: &S,
        renames: &drizzle_migrations::RenameHints,
    ) -> drizzle_core::error::Result<()> {
        let live = self.introspect().await?;
        let desired = schema.to_snapshot();
        let generated = drizzle_migrations::diff_with(
            &live,
            &desired,
            &drizzle_migrations::DiffOptions::new().with_renames(renames.clone()),
        )
        .map_err(|e| DrizzleError::Other(e.to_string().into()))?;
        let mut lost = Vec::with_capacity(generated.data_loss.len());
        for drop in &generated.data_loss {
            let sql = drop.count_sql(drizzle_types::Dialect::SQLite);
            lost.push((drop.clone(), query_i64(&self.conn, &sql).await?));
        }
        crate::builder::refuse_data_loss(&lost)?;
        let operation =
            drizzle_migrations::Migration::with_hash("push", "", 0, generated.statements);
        let execution = operation
            .sqlite_execution()
            .map_err(|error| DrizzleError::Other(error.to_string().into()))?;
        let foreign_keys_were_enabled = sqlite_foreign_keys_enabled(&self.conn).await?;
        let suspend_foreign_keys = execution.suspends_foreign_keys() && foreign_keys_were_enabled;
        if suspend_foreign_keys && let Err(error) = set_sqlite_foreign_keys(&self.conn, false).await
        {
            let restore = set_sqlite_foreign_keys(&self.conn, true).await;
            return super::finish_foreign_key_scope(Err(error), restore);
        }

        let result = async {
            let tx = self
                .conn
                .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
                .await
                .map_err(DrizzleError::from)?;
            let transaction_result = async {
                run_sqlite_statements(&tx, execution).await?;
                if execution.suspends_foreign_keys() {
                    verify_sqlite_foreign_keys(&tx).await?;
                }
                Ok::<_, DrizzleError>(())
            }
            .await;
            match transaction_result {
                Ok(()) => tx.commit().await.map_err(DrizzleError::from),
                Err(error) => {
                    tx.rollback().await.ok();
                    Err(error)
                }
            }
        }
        .await;
        let restore = if suspend_foreign_keys {
            set_sqlite_foreign_keys(&self.conn, true).await
        } else {
            Ok(())
        };
        super::finish_foreign_key_scope(result, restore)
    }
}

// =============================================================================
// Query API: find_many / find_first
// =============================================================================

#[cfg(feature = "query")]
use drizzle_core::query::DeserializeStore as _;
#[cfg(feature = "query")]
use drizzle_core::query::FromJsonObject as _;

#[cfg(feature = "query")]
impl common::private::Sealed for Connection {}

// Positional rows: base columns decode via `TryFrom<&Row>` by index.
#[cfg(feature = "query")]
impl common::QueryRowFormat for Connection {
    const WRAP_BASE_JSON: bool = false;
}

// AllColumns: read base from individual row columns via TryFrom<Row>
#[cfg(feature = "query")]
impl<'db, 'a, Schema, T, Rels, Cl>
    common::DrizzleQueryBuilder<
        'db,
        'a,
        &'db Drizzle<Schema>,
        Schema,
        T,
        Rels,
        drizzle_core::query::AllColumns,
        Cl,
    >
{
    /// Runs the relational query and returns every root row with its loaded
    /// relations.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded.
    pub async fn find_many(
        self,
    ) -> drizzle_core::error::Result<
        Vec<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::Select,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::Select: for<'r> TryFrom<&'r ::libsql::Row>,
        for<'r> <<T as drizzle_core::query::QueryTable>::Select as TryFrom<&'r ::libsql::Row>>::Error:
            Into<drizzle_core::error::DrizzleError>,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::Select>
            + drizzle_core::query::RenderRelations<'a, SQLiteValue<'a>>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        let num_base_cols = T::COLUMN_NAMES.len();

        let builder = self.builder;
        let mut rendered = Vec::new();
        builder.relations.render_into(&mut rendered);
        let query_sql = drizzle_core::query::build_query_sql(
            T::TABLE,
            T::COLUMN_NAMES,
            T::BLOB_COLUMNS,
            T::JSON_PROJECTIONS,
            rendered,
            builder.where_sql,
            builder.order_by_sql,
            builder.limit,
            builder.offset,
            false,
        );
        let (sql, bind_params) = query_sql.build();
        drizzle_core::drizzle_trace_query!(&sql, bind_params.len());

        let params: Vec<libsql::Value> = bind_params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();
        let (mut raw_rows, cached) = self
            .runner
            .libsql_statement_cache
            .query(&self.runner.conn, &sql, params)
            .await
            .map_err(drizzle_core::error::DrizzleError::from)
            .with_query(|| QueryContext::new(&sql, &bind_params))?;
        let mut results = Vec::new();

        while let Some(row) = raw_rows
            .next()
            .await
            .map_err(drizzle_core::error::DrizzleError::from)
            .with_query(|| QueryContext::new(&sql, &bind_params))?
        {
            let base = <T as drizzle_core::query::QueryTable>::Select::try_from(&row)
                .map_err(Into::into)?;

            let mut rel_col = num_base_cols;
            let mut next_rel = || {
                let idx = i32::try_from(rel_col).map_err(|_| {
                    drizzle_core::error::DrizzleError::Other("column index overflow".into())
                })?;
                let json = row
                    .get::<Option<String>>(idx)
                    .map_err(drizzle_core::error::DrizzleError::from)?;
                rel_col += 1;
                Ok(json)
            };
            let store =
                <Rels as drizzle_core::query::BuildStore>::Store::from_json_columns(&mut next_rel)?;

            results.push(<Rels as drizzle_core::query::BuildRow<_>>::assemble(
                base, store,
            ));
        }

        drop(raw_rows);
        self.runner.libsql_statement_cache.store(cached);
        Ok(results)
    }
}

// AllColumns find_first: requires no LIMIT set yet (internally adds LIMIT 1)
#[cfg(feature = "query")]
impl<'db, 'a, Schema, T, Rels, W, Ord>
    common::DrizzleQueryBuilder<
        'db,
        'a,
        &'db Drizzle<Schema>,
        Schema,
        T,
        Rels,
        drizzle_core::query::AllColumns,
        drizzle_core::query::Clauses<W, Ord, drizzle_core::query::NoLimit>,
    >
{
    /// Runs the relational query with `LIMIT 1` and returns the first root row,
    /// or `None` when nothing matches.
    ///
    /// Available only while no `.limit(..)` is set.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the row cannot be decoded.
    pub async fn find_first(
        self,
    ) -> drizzle_core::error::Result<
        Option<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::Select,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::Select: for<'r> TryFrom<&'r ::libsql::Row>,
        for<'r> <<T as drizzle_core::query::QueryTable>::Select as TryFrom<&'r ::libsql::Row>>::Error:
            Into<drizzle_core::error::DrizzleError>,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::Select>
            + drizzle_core::query::RenderRelations<'a, SQLiteValue<'a>>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.limit(1).find_many().await?.into_iter().next())
    }
}

// PartialColumns: read base from a single JSON "__base" column via FromJsonObject
#[cfg(feature = "query")]
impl<'db, 'a, Schema, T, Rels, Cl>
    common::DrizzleQueryBuilder<
        'db,
        'a,
        &'db Drizzle<Schema>,
        Schema,
        T,
        Rels,
        drizzle_core::query::PartialColumns,
        Cl,
    >
{
    /// Runs the relational query and returns every root row with its loaded
    /// relations, in the table's `PartialSelect*` shape.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row cannot be decoded.
    pub async fn find_many(
        self,
    ) -> drizzle_core::error::Result<
        Vec<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::PartialSelect,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::PartialSelect: drizzle_core::query::FromJsonObject,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::PartialSelect>
            + drizzle_core::query::RenderRelations<'a, SQLiteValue<'a>>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        let builder = self.builder;
        let column_names = &builder.cols.columns;
        let mut rendered = Vec::new();
        builder.relations.render_into(&mut rendered);
        let col_refs: Vec<&str> = column_names.clone();
        let query_sql = drizzle_core::query::build_query_sql(
            T::TABLE,
            &col_refs,
            T::BLOB_COLUMNS,
            T::JSON_PROJECTIONS,
            rendered,
            builder.where_sql,
            builder.order_by_sql,
            builder.limit,
            builder.offset,
            true,
        );
        let (sql, bind_params) = query_sql.build();
        drizzle_core::drizzle_trace_query!(&sql, bind_params.len());

        let params: Vec<libsql::Value> = bind_params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();
        let (mut raw_rows, cached) = self
            .runner
            .libsql_statement_cache
            .query(&self.runner.conn, &sql, params)
            .await
            .map_err(drizzle_core::error::DrizzleError::from)
            .with_query(|| QueryContext::new(&sql, &bind_params))?;
        let mut results = Vec::new();

        while let Some(row) = raw_rows
            .next()
            .await
            .map_err(drizzle_core::error::DrizzleError::from)
            .with_query(|| QueryContext::new(&sql, &bind_params))?
        {
            // Column 0 is the JSON "__base" object
            let base_json: String = row
                .get::<String>(0)
                .map_err(drizzle_core::error::DrizzleError::from)?;
            let base = <T as drizzle_core::query::QueryTable>::PartialSelect::from_json_str(
                &base_json, "base",
            )?;

            let mut rel_col = 1usize;
            let mut next_rel = || {
                let idx = i32::try_from(rel_col).map_err(|_| {
                    drizzle_core::error::DrizzleError::Other("column index overflow".into())
                })?;
                let json = row
                    .get::<Option<String>>(idx)
                    .map_err(drizzle_core::error::DrizzleError::from)?;
                rel_col += 1;
                Ok(json)
            };
            let store =
                <Rels as drizzle_core::query::BuildStore>::Store::from_json_columns(&mut next_rel)?;

            results.push(<Rels as drizzle_core::query::BuildRow<_>>::assemble(
                base, store,
            ));
        }

        drop(raw_rows);
        self.runner.libsql_statement_cache.store(cached);
        Ok(results)
    }
}

// PartialColumns find_first: requires no LIMIT set yet
#[cfg(feature = "query")]
impl<'db, 'a, Schema, T, Rels, W, Ord>
    common::DrizzleQueryBuilder<
        'db,
        'a,
        &'db Drizzle<Schema>,
        Schema,
        T,
        Rels,
        drizzle_core::query::PartialColumns,
        drizzle_core::query::Clauses<W, Ord, drizzle_core::query::NoLimit>,
    >
{
    /// Runs the relational query with `LIMIT 1` and returns the first root row,
    /// or `None` when nothing matches.
    ///
    /// Available only while no `.limit(..)` is set.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the row cannot be decoded.
    pub async fn find_first(
        self,
    ) -> drizzle_core::error::Result<
        Option<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::PartialSelect,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::PartialSelect: drizzle_core::query::FromJsonObject,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::PartialSelect>
            + drizzle_core::query::RenderRelations<'a, SQLiteValue<'a>>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.limit(1).find_many().await?.into_iter().next())
    }
}

#[cfg(feature = "query")]
impl<'a, T, Rels>
    common::DrizzlePreparedQuery<'a, Connection, T, Rels, drizzle_core::query::AllColumns>
{
    /// Runs the prepared relational query with `params` bound and returns
    /// every root row with its loaded relations.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_many<const N: usize>(
        &self,
        conn: &impl prepared::LibsqlExecutor,
        params: [drizzle_core::param::ParamBind<'a, SQLiteValue<'a>>; N],
    ) -> drizzle_core::error::Result<
        Vec<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::Select,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::Select: for<'r> TryFrom<&'r ::libsql::Row>,
        for<'r> <<T as drizzle_core::query::QueryTable>::Select as TryFrom<&'r ::libsql::Row>>::Error:
            Into<drizzle_core::error::DrizzleError>,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::Select>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        let num_base_cols = T::COLUMN_NAMES.len();
        let (sql_str, params) = self.inner.bind(params)?;
        let mut driver_params = Vec::with_capacity(self.inner.params.len());
        driver_params.extend(params.map(Into::into));
        let mut raw_rows = conn.fetch(sql_str, driver_params).await?;
        let mut results = Vec::new();

        while let Some(row) = raw_rows.next().await? {
            let base = <T as drizzle_core::query::QueryTable>::Select::try_from(&row)
                .map_err(Into::into)?;

            let mut rel_col = num_base_cols;
            let mut next_rel = || {
                let idx = i32::try_from(rel_col).map_err(|_| {
                    drizzle_core::error::DrizzleError::Other("column index overflow".into())
                })?;
                let json = row
                    .get::<Option<String>>(idx)
                    .map_err(drizzle_core::error::DrizzleError::from)?;
                rel_col += 1;
                Ok(json)
            };
            let store =
                <Rels as drizzle_core::query::BuildStore>::Store::from_json_columns(&mut next_rel)?;

            results.push(<Rels as drizzle_core::query::BuildRow<_>>::assemble(
                base, store,
            ));
        }

        Ok(results)
    }

    /// Runs the prepared relational query and returns its first root row, or
    /// `None` when nothing matches.
    ///
    /// Every matching row is still fetched; call `.limit(1)` before
    /// `.prepare()` to limit the query itself.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_first<const N: usize>(
        &self,
        conn: &impl prepared::LibsqlExecutor,
        params: [drizzle_core::param::ParamBind<'a, SQLiteValue<'a>>; N],
    ) -> drizzle_core::error::Result<
        Option<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::Select,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::Select: for<'r> TryFrom<&'r ::libsql::Row>,
        for<'r> <<T as drizzle_core::query::QueryTable>::Select as TryFrom<&'r ::libsql::Row>>::Error:
            Into<drizzle_core::error::DrizzleError>,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::Select>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.find_many(conn, params).await?.into_iter().next())
    }
}

#[cfg(feature = "query")]
impl<'a, T, Rels>
    common::DrizzlePreparedQuery<'a, Connection, T, Rels, drizzle_core::query::PartialColumns>
{
    /// Runs the prepared relational query with `params` bound and returns
    /// every root row with its loaded relations.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_many<const N: usize>(
        &self,
        conn: &impl prepared::LibsqlExecutor,
        params: [drizzle_core::param::ParamBind<'a, SQLiteValue<'a>>; N],
    ) -> drizzle_core::error::Result<
        Vec<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::PartialSelect,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::PartialSelect: drizzle_core::query::FromJsonObject,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::PartialSelect>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        let (sql_str, params) = self.inner.bind(params)?;
        let mut driver_params = Vec::with_capacity(self.inner.params.len());
        driver_params.extend(params.map(Into::into));
        let mut raw_rows = conn.fetch(sql_str, driver_params).await?;
        let mut results = Vec::new();

        while let Some(row) = raw_rows.next().await? {
            let base_json: String = row
                .get::<String>(0)
                .map_err(drizzle_core::error::DrizzleError::from)?;
            let base = <T as drizzle_core::query::QueryTable>::PartialSelect::from_json_str(
                &base_json, "base",
            )?;

            let mut rel_col = 1usize;
            let mut next_rel = || {
                let idx = i32::try_from(rel_col).map_err(|_| {
                    drizzle_core::error::DrizzleError::Other("column index overflow".into())
                })?;
                let json = row
                    .get::<Option<String>>(idx)
                    .map_err(drizzle_core::error::DrizzleError::from)?;
                rel_col += 1;
                Ok(json)
            };
            let store =
                <Rels as drizzle_core::query::BuildStore>::Store::from_json_columns(&mut next_rel)?;

            results.push(<Rels as drizzle_core::query::BuildRow<_>>::assemble(
                base, store,
            ));
        }

        Ok(results)
    }

    /// Runs the prepared relational query and returns its first root row, or
    /// `None` when nothing matches.
    ///
    /// Every matching row is still fetched; call `.limit(1)` before
    /// `.prepare()` to limit the query itself.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_first<const N: usize>(
        &self,
        conn: &impl prepared::LibsqlExecutor,
        params: [drizzle_core::param::ParamBind<'a, SQLiteValue<'a>>; N],
    ) -> drizzle_core::error::Result<
        Option<
            <Rels as drizzle_core::query::BuildRow<
                <T as drizzle_core::query::QueryTable>::PartialSelect,
            >>::Row,
        >,
    >
    where
        T: drizzle_core::query::QueryTable,
        <T as drizzle_core::query::QueryTable>::PartialSelect: drizzle_core::query::FromJsonObject,
        Rels: drizzle_core::query::BuildRow<<T as drizzle_core::query::QueryTable>::PartialSelect>,
        <Rels as drizzle_core::query::BuildStore>::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.find_many(conn, params).await?.into_iter().next())
    }
}

#[cfg(feature = "libsql")]
impl<S, Schema, State, Table, Mk, Rw, Grouped>
    DrizzleBuilder<'_, S, QueryBuilder<'_, Schema, State, Table, Mk, Rw, Grouped>, State>
{
    /// Runs the statement and returns the number of rows it changed.
    ///
    /// Use it for `INSERT`, `UPDATE`, and `DELETE`. A statement with a
    /// `RETURNING` clause still runs to completion; its returned rows are
    /// counted, not decoded (use [`all`](Self::all) to read them).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use drizzle::sqlite::prelude::*;
    /// # use drizzle::sqlite::libsql::Drizzle;
    /// # #[SQLiteTable] struct Users { #[column(primary)] id: i64, name: String, age: i64 }
    /// # #[derive(SQLiteSchema)] struct Schema { users: Users }
    /// # async fn example(db: &Drizzle<Schema>, users: Users) -> drizzle::Result<()> {
    /// use drizzle::core::expr::eq;
    ///
    /// let changed = db
    ///     .update(users)
    ///     .set(UpdateUsers::default().with_age(42))
    ///     .r#where(eq(users.id, 1))
    ///     .execute().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the statement, for
    /// example on a constraint violation. The error carries the SQL and its
    /// parameters ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
    pub async fn execute(self) -> drizzle_core::error::Result<u64>
    where
        State: builder::ExecutableState,
    {
        let (sql_str, params) = self.builder.sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();
        self.runner
            .libsql_statement_cache
            .execute(&self.runner.conn, &sql_str, driver_params)
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))
    }

    /// Runs the query and decodes every row into `R`.
    ///
    /// `R` is usually the generated `Select*` model (for `select(())`), a
    /// tuple matching the selected columns, or a type deriving `SQLiteFromRow`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use drizzle::sqlite::prelude::*;
    /// # use drizzle::sqlite::libsql::Drizzle;
    /// # #[SQLiteTable] struct Users { #[column(primary)] id: i64, name: String, age: i64 }
    /// # #[derive(SQLiteSchema)] struct Schema { users: Users }
    /// # async fn example(db: &Drizzle<Schema>, users: Users) -> drizzle::Result<()> {
    /// use drizzle::core::expr::gt;
    ///
    /// let adults: Vec<SelectUsers> = db.select(()).from(users).r#where(gt(users.age, 18)).all().await?;
    /// let names: Vec<(i64, String)> = db.select((users.id, users.name)).from(users).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the query, or when a
    /// row cannot be decoded into `R`. Query errors carry the SQL and its
    /// parameters ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
    ///
    /// # Compile-time checks
    ///
    /// The call does not compile unless:
    ///
    /// - every column the query reads (in `SELECT`, `WHERE`, `ORDER BY`, ...)
    ///   belongs to a table in its `FROM`/`JOIN` list;
    /// - `R` matches the selection: one field per selected column, with a
    ///   compatible type, and `Option<T>` wherever the value can be `NULL`
    ///   (a nullable column, or any column of an outer-joined table);
    /// - with `GROUP BY`, each column in a selected tuple is grouped or
    ///   aggregated;
    /// - a raw `sql!` selection carries an explicit result type.
    pub async fn all<R, Proof, AggProof>(self) -> drizzle_core::error::Result<Vec<R>>
    where
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::DecodeSelectedRef<&'r ::libsql::Row, R>
            + drizzle_core::row::MarkerScopeValidFor<Proof>
            + drizzle_core::row::StrictDecodeMarker
            + drizzle_core::row::MarkerColumnCountValid<::libsql::Row, Rw, R, Proof>,
        Mk: drizzle_core::row::MarkerAggValidFor<Grouped, AggProof>,
    {
        let (sql_str, params) = self.builder.sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();
        let (mut rows, cached) = self
            .runner
            .libsql_statement_cache
            .query(&self.runner.conn, &sql_str, driver_params)
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))?;
        let mut decoded = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))?
        {
            decoded.push(<Mk as drizzle_core::row::DecodeSelectedRef<
                &::libsql::Row,
                R,
            >>::decode(&row)?);
        }
        drop(rows);
        self.runner.libsql_statement_cache.store(cached);
        Ok(decoded)
    }

    /// Runs the query and returns its rows, decoded into the row type the
    /// query infers from its selection.
    ///
    /// Unlike [`all`](Self::all), you do not pick the row type: `select(())`
    /// yields the table's `Select*` model and a column tuple yields a tuple.
    /// Rows are fetched lazily: call `next().await` on the result, or
    /// `collect().await` to gather them.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run the query. Decoding
    /// errors surface per row.
    ///
    /// # Compile-time checks
    ///
    /// The same scope and grouping checks as [`all`](Self::all).
    pub async fn rows<Proof, AggProof>(self) -> drizzle_core::error::Result<Rows<Rw>>
    where
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::MarkerScopeValidFor<Proof>
            + drizzle_core::row::StrictDecodeMarker
            + drizzle_core::row::MarkerColumnCountValid<::libsql::Row, Rw, Rw, Proof>,
        Mk: drizzle_core::row::MarkerAggValidFor<Grouped, AggProof>,
        Rw: for<'r> TryFrom<&'r libsql::Row>,
        for<'r> <Rw as TryFrom<&'r libsql::Row>>::Error: Into<drizzle_core::error::DrizzleError>,
    {
        let (sql_str, params) = self.builder.sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();

        let rows = self
            .runner
            .conn
            .query(&sql_str, driver_params)
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))?;
        Ok(Rows::new(rows))
    }

    /// Runs the query and decodes its first row into `R`.
    ///
    /// Rows after the first are ignored; add `.limit(1)` if the query could
    /// match many.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use drizzle::sqlite::prelude::*;
    /// # use drizzle::sqlite::libsql::Drizzle;
    /// # #[SQLiteTable] struct Users { #[column(primary)] id: i64, name: String, age: i64 }
    /// # #[derive(SQLiteSchema)] struct Schema { users: Users }
    /// # async fn example(db: &Drizzle<Schema>, users: Users) -> drizzle::Result<()> {
    /// use drizzle::core::expr::eq;
    ///
    /// let user: Option<SelectUsers> =
    ///     db.select(()).from(users).r#where(eq(users.id, 1)).get().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Returns `None` when no row matches. A query that always returns one
    /// row (only aggregates, with no GROUP BY, HAVING, ORDER BY, LIMIT, OFFSET
    /// or set operation) returns the row itself, and fails with
    /// [`DrizzleError::NotFound`](drizzle_core::error::DrizzleError::NotFound)
    /// if the database returns none.
    ///
    /// # Errors
    ///
    /// Returns an error when libsql cannot prepare or run
    /// the query or the row cannot be decoded into `R`.
    ///
    /// # Compile-time checks
    ///
    /// The same scope, `NULL`, and grouping checks as [`all`](Self::all).
    pub async fn get<R, Proof, AggProof>(
        self,
    ) -> drizzle_core::error::Result<drizzle_core::row::GetRow<Mk, Grouped, State, R>>
    where
        Mk: drizzle_core::row::QueryRows<Grouped, State>,
        State: builder::ExecutableState,
        for<'r> Mk: drizzle_core::row::DecodeSelectedRef<&'r ::libsql::Row, R>
            + drizzle_core::row::MarkerScopeValidFor<Proof>
            + drizzle_core::row::StrictDecodeMarker
            + drizzle_core::row::MarkerColumnCountValid<::libsql::Row, Rw, R, Proof>,
        Mk: drizzle_core::row::MarkerAggValidFor<Grouped, AggProof>,
    {
        let (sql_str, params) = self.builder.sql.build();
        drizzle_core::drizzle_trace_query!(&sql_str, params.len());
        let driver_params: Vec<libsql::Value> = params
            .iter()
            .copied()
            .map(std::convert::Into::into)
            .collect();
        let (mut rows, cached) = self
            .runner
            .libsql_statement_cache
            .query(&self.runner.conn, &sql_str, driver_params)
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))?;
        let result = rows
            .next()
            .await
            .with_query(|| QueryContext::new(&sql_str, &params))?
            .map(|row| {
                <Mk as drizzle_core::row::DecodeSelectedRef<&::libsql::Row, R>>::decode(&row)
            })
            .transpose();
        drop(rows);
        if result.is_ok() {
            self.runner.libsql_statement_cache.store(cached);
        }
        let row = result?;
        drizzle_core::row::first_row::<Mk, Grouped, State, R>(row)
    }
}
