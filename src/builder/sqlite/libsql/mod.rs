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
//! A savepoint nests inside a transaction. When it fails, only its own changes
//! roll back.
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
//! The handle keeps the 16 statements it used last compiled, and reuses one
//! when a query has the same SQL. A transaction does the same with statements of
//! its own.
//!
//! A prepared statement uses these too when it runs on the handle or on the
//! transaction, as in `find.all(&db, [])`. On `db.conn()` every run compiles it
//! again.
//!
//! On a remote database compiling a statement is a request, so a repeated query
//! saves one. An `INSERT`, `UPDATE` or `DELETE` without `RETURNING` is sent
//! without compiling it first. An embedded replica compiles its local reads each
//! time.

pub(crate) mod cache;
pub(crate) mod prepared;
pub(crate) mod run;

use drizzle_core::error::DrizzleError;
use drizzle_core::prepared::prepare_render;
use libsql::{Connection, Row};

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{self, QueryBuilder},
    values::SQLiteValue,
};

use crate::builder::sqlite::common;
use crate::builder::sqlite::rows::LibSQLRows as Rows;
use crate::transaction::sqlite::libsql::Transaction;

/// The libsql database handle: a [`libsql::Connection`] plus the schema's table handles.
///
/// Create it with `Drizzle::new(conn)`, then build queries with
/// `select`, `insert`, `update`, and `delete`.
pub type Drizzle<Schema = ()> = common::Drizzle<Connection, Schema>;
/// A query attached to a [`Drizzle`] handle, ready to run with `.execute()`,
/// `.all()`, `.get()`, or `.rows()`.
pub type DrizzleBuilder<'a, Schema, Builder, State> =
    common::DrizzleBuilder<'a, &'a common::Drizzle<Connection, Schema>, Schema, Builder, State>;

impl<Schema> common::Drizzle<Connection, Schema> {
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

    crate::builder::sqlite::common::sqlite_pragma_method!(handle [async] [.await]);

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
        Ok(Transaction::new(
            tx,
            config,
            self.schema,
            self.libsql_statement_cache.for_transaction(),
        ))
    }
}

impl<Schema> Drizzle<Schema>
where
    Schema: drizzle_migrations::Schema,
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
        let statements = crate::builder::create_statements::<Schema>()?;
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
    execution: drizzle_migrations::SQLiteMigrationExecution<'_>,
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

/// Reads `sqlite_master` into a repair [`Catalog`](drizzle_migrations::repair::Catalog).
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

/// Finishes interrupted migrations, or fails when there are some and `repair`
/// is off. Returns the repaired tags.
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
        let plan = drizzle_migrations::repair::plan(migration, &catalog);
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

        Ok(drizzle_migrations::schema::Snapshot::SQLite(snapshot))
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
    /// A table that `schema` does not have goes too: a database file is taken
    /// to be the schema's alone.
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
    /// The answer stays right on a later push: a rename whose new name exists
    /// is skipped.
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

#[cfg(feature = "query")]
use crate::builder::relational::{DecodeRow, Loaded, PositionalRow, TryIntoSelect};

// Positional rows: base columns decode via `TryFrom<&Row>` by index.
#[cfg(feature = "query")]
impl common::QueryRowFormat for Connection {}

#[cfg(feature = "query")]
impl PositionalRow for Row {
    fn json(&self, index: usize) -> drizzle_core::error::Result<Option<std::borrow::Cow<'_, str>>> {
        let index = i32::try_from(index)
            .map_err(|_| DrizzleError::Other("column index overflow".into()))?;
        let text: Option<String> = self.get(index)?;
        Ok(text.map(std::borrow::Cow::Owned))
    }
}

#[cfg(feature = "query")]
impl TryIntoSelect for Row {}

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    async impl[Schema] SQLiteValue<'q>, &'db Drizzle<Schema>, for<'r> &'r Row
}

#[cfg(feature = "query")]
impl<T, Rels, Cols> common::DrizzlePreparedQuery<'_, Connection, T, Rels, Cols> {
    /// Runs the prepared relational query with `params` bound and returns
    /// every root row with its loaded relations.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_many<'b, const N: usize>(
        &'b self,
        conn: &impl prepared::LibSQLExecutor,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<Loaded<T, Rels, Cols>>>
    where
        T: drizzle_core::query::QueryTable,
        Cols: for<'r> DecodeRow<T, &'r Row>,
        Rels: drizzle_core::query::BuildRow<Cols::Model>,
        Rels::Store: drizzle_core::query::DeserializeStore,
    {
        let (sql, params) = self.inner.bind(params)?;
        let params = params.into_iter().map(Into::into).collect();
        let mut rows = prepared::query(conn, sql, params).await?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().await? {
            results.push(Cols::decode::<Rels>(&row)?);
        }
        rows.finish();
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
    pub async fn find_first<'b, const N: usize>(
        &'b self,
        conn: &impl prepared::LibSQLExecutor,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<Loaded<T, Rels, Cols>>>
    where
        T: drizzle_core::query::QueryTable,
        Cols: for<'r> DecodeRow<T, &'r Row>,
        Rels: drizzle_core::query::BuildRow<Cols::Model>,
        Rels::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.find_many(conn, params).await?.into_iter().next())
    }
}

crate::builder::run::query_methods! {
    async impl[] DrizzleBuilder<'_>, for<'r> &'r Row;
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
    execute;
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
    all;
    /// Rows are fetched one at a time: call `next().await` on the result, or
    /// `collect().await` to gather them.
    rows;
    /// Rows after the first are ignored; add `.limit(1)` to a query that could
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
    get;
}
