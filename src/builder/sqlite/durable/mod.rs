//! Cloudflare Durable Objects SQL storage driver (sync, WASM-only).
//!
//! Each Durable Object has its own embedded SQLite database. The driver runs
//! on a [`DurableStorage`], built once from the object's `State`. Unlike
//! [D1](super::d1), it supports transactions and nested savepoints.
//!
//! # Requirements
//!
//! - `target_arch = "wasm32"`: bindings only link inside a Worker runtime.
//! - The `worker` crate (no extra feature needed for DO SQL).
//!
//! Enable the `durable` feature on `drizzle` in your Worker crate:
//!
//! ```toml
//! [dependencies]
//! drizzle = { version = "0.6", features = ["durable", "uuid"] }
//! worker = "0.8"
//! ```
//!
//! # Quick start
//!
//! Create the handle and migrate in `DurableObject::new`, and keep the handle on the
//! object. The runtime delivers no event before the constructor returns, so every
//! event sees the current schema.
//!
//! ```ignore
//! use drizzle::migrations::Tracking;
//! use drizzle::sqlite::durable::{Drizzle, DurableStorage};
//! use drizzle::sqlite::prelude::*;
//! use worker::{DurableObject, Env, Request, Response, State, durable_object};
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
//! #[durable_object]
//! pub struct Counter {
//!     db: Drizzle<AppSchema>,
//! }
//!
//! impl DurableObject for Counter {
//!     fn new(mut state: State, _env: Env) -> Self {
//!         // Runs once per instantiation (cold start or after eviction).
//!         // `include_migrations!` embeds the migration files at compile time.
//!         let migrations = drizzle::include_migrations!("./drizzle");
//!         let (db, _) = Drizzle::new(DurableStorage::new(&mut state));
//!         db.migrate(&migrations, Tracking::SQLITE)
//!             .expect("durable migrations failed");
//!         Self { db }
//!     }
//!
//!     async fn fetch(&self, _req: Request) -> worker::Result<Response> {
//!         let AppSchema { user } = *self.db.schema();
//!         // `worker::Error` has no `From<drizzle::error::DrizzleError>`, so
//!         // convert drizzle errors before using `?`.
//!         let users: Vec<SelectUser> = self
//!             .db
//!             .transaction(|tx| {
//!                 tx.insert(user).values([InsertUser::new("Alice")]).execute()?;
//!                 tx.select(()).from(user).all()
//!             })
//!             .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!         Response::ok(format!("{} users", users.len()))
//!     }
//! }
//! ```
//!
//! [`examples/durable_object`]: https://github.com/themixednuts/drizzle-rs/tree/main/examples/durable_object
//!
//! # Notes
//!
//! - **The query builder reads rows by position**, as on the native drivers, so
//!   joined tables may share column names. A row type is a generated `Select*`
//!   model, a tuple of the selected columns, or a type deriving
//!   [`SQLiteFromRow`](crate::sqlite::SQLiteFromRow).
//! - **Integers are limited to ±2^53.** Parameters and results travel as
//!   JavaScript numbers. Binding or reading a larger integer is an error, so
//!   it is never silently rounded. Store such values as TEXT.
//! - **Transactions run through the runtime.** Durable Object SQL rejects
//!   `BEGIN`, `COMMIT` and `SAVEPOINT` statements, so [`Drizzle::transaction`]
//!   and [`Transaction::savepoint`] use the storage's `transactionSync`, which
//!   nests savepoints. Their callbacks must stay synchronous, as the rest of
//!   this driver is.
//! - **Writes are atomic per event anyway.** The runtime commits the writes an
//!   event makes without an intervening `await` together, so a transaction is
//!   for rolling back on an error, not for isolation.
//!
//! # Statement caching
//!
//! None: a Durable Object's SQL API takes the SQL text of each call and has no
//! prepared statements. `.prepare()` still saves rendering the SQL each time.

pub(crate) mod prepared;
pub(crate) mod run;
mod storage;

pub use storage::DurableStorage;

use ::worker::SqlStorage;
use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_core::prepared::prepare_render;
use drizzle_core::traits::ToSQL;

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{self, QueryBuilder},
    row::SQLiteRow,
    values::SQLiteValue,
};

use crate::builder::sqlite::common;
use crate::builder::sqlite::js::js_error;
use crate::builder::sqlite::rows::Rows;

/// The Durable Object database handle: a [`DurableStorage`] plus the schema's
/// table handles.
///
/// Create it with `Drizzle::new(DurableStorage::new(&mut state))`, then build
/// queries with `select`, `insert`, `update`, and `delete`.
pub type Drizzle<Schema = ()> = common::Drizzle<DurableStorage, Schema>;
/// A query attached to a [`Drizzle`] handle, ready to run with `.execute()`,
/// `.all()`, `.get()`, or `.rows()`.
pub type DrizzleBuilder<'a, Schema, Builder, State> =
    common::DrizzleBuilder<'a, &'a common::Drizzle<DurableStorage, Schema>, Schema, Builder, State>;

// A Worker reads integers as JavaScript numbers, exact only up to 2^53. The
// base row therefore arrives as one JSON `"__base"` column, with BLOBs
// hex-encoded, like each relation's `"__rel_<name>"` column.
#[cfg(feature = "query")]
impl common::QueryRowFormat for DurableStorage {
    const WRAP_BASE_JSON: bool = true;
}

impl<Schema> common::Drizzle<DurableStorage, Schema> {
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

    crate::builder::sqlite::common::sqlite_pragma_method!(handle [] []);

    /// Runs `f` inside a transaction and returns its value.
    ///
    /// The transaction commits when `f` returns `Ok` and rolls back when it
    /// returns `Err` or panics (the panic then continues). It runs through the
    /// storage's `transactionSync`, because Durable Object SQL rejects
    /// `BEGIN`.
    ///
    /// The [`Transaction`] has the query methods of the handle, plus
    /// [`Transaction::savepoint`].
    ///
    /// [`Transaction::savepoint`]: crate::transaction::sqlite::durable::Transaction::savepoint
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or [`DrizzleError::TransactionError`] when
    /// the runtime fails to commit.
    pub fn transaction<F, R>(&self, f: F) -> drizzle_core::error::Result<R>
    where
        Schema: Copy,
        F: FnOnce(
            &crate::transaction::sqlite::durable::Transaction<Schema>,
        ) -> drizzle_core::error::Result<R>,
    {
        drizzle_core::drizzle_trace_tx!("begin", "sqlite.durable");
        let tx =
            crate::transaction::sqlite::durable::Transaction::new(self.conn.clone(), self.schema);
        let result = self.conn.transaction(|| f(&tx));
        if result.is_ok() {
            drizzle_core::drizzle_trace_tx!("commit", "sqlite.durable");
        } else {
            drizzle_core::drizzle_trace_tx!("rollback", "sqlite.durable");
        }
        result
    }
}

impl<Schema> Drizzle<Schema>
where
    Schema: drizzle_migrations::Schema,
{
    /// Creates every table, index, and view in the schema.
    ///
    /// The statements run one by one, outside a transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when the schema's statements cannot be generated or
    /// one of them fails; earlier statements stay applied.
    pub fn create(&self) -> drizzle_core::error::Result<()> {
        for stmt in crate::builder::create_statements::<Schema>()? {
            self.conn.sql().exec(&stmt, None).map_err(js_error)?;
        }
        Ok(())
    }
}

impl<Schema> common::Drizzle<DurableStorage, Schema>
where
    Schema: Copy,
{
    /// Applies the migrations that have not run yet.
    ///
    /// Creates the tracking table if needed, then runs every pending
    /// migration and records it in one transaction.
    ///
    /// # Call this from `DurableObject::new`, not `fetch`
    ///
    /// Each Durable Object has its own database, so it migrates itself. The
    /// constructor runs once per instantiation (a cold start, or after an
    /// eviction), and the runtime delivers no event before it returns. In `fetch`,
    /// `migrate` would read the tracking table on every request. The
    /// [module docs](self) have an example.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::UnsupportedMigrationExecution`] when a pending
    /// migration suspends foreign keys (`PRAGMA foreign_keys=OFF`, as table
    /// rebuilds do), which this driver cannot run, and an error when the
    /// tracking table holds an unfinished ("dirty") row or a statement fails
    /// (the transaction is rolled back).
    pub fn migrate(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
        let set = drizzle_migrations::Migrations::with_tracking(
            migrations.to_vec(),
            drizzle_types::Dialect::SQLite,
            tracking,
        );

        let sql = self.conn.sql();
        let applied_before_table_write =
            durable_applied_names_before_migration_table_write(sql, &set)?;
        super::reject_foreign_key_suspending_migrations(
            set.pending(&applied_before_table_write),
            "Durable Object",
        )?;
        ensure_durable_migration_table(sql, &set)?;

        // This path never leaves a dirty row, since it runs in one transaction, but
        // another driver on the same database may have left one.
        let dirty_cursor = sql.exec(&set.dirty_names_sql(), None).map_err(js_error)?;
        let dirty_names: Vec<String> = dirty_cursor
            .to_array::<AppliedName>()
            .map_err(js_error)?
            .into_iter()
            .map(|r| r.name)
            .collect();
        if let Some(error) = set.interrupted_migration_error(&dirty_names) {
            return Err(DrizzleError::Other(error.to_string().into()));
        }

        let applied_sql = set.applied_names_sql();
        let applied_cursor = sql.exec(&applied_sql, None).map_err(js_error)?;
        let applied_names: Vec<String> = applied_cursor
            .to_array::<AppliedName>()
            .map_err(js_error)?
            .into_iter()
            .map(|r| r.name)
            .collect();

        let pending: Vec<_> = set.pending(&applied_names).collect();
        if pending.is_empty() {
            return Ok(drizzle_migrations::MigrateOutcome::UpToDate);
        }
        super::reject_foreign_key_suspending_migrations(pending.iter().copied(), "Durable Object")?;

        let applied = self.transaction(|tx| {
            let mut applied = Vec::with_capacity(pending.len());
            for migration in &pending {
                for stmt in migration.statements() {
                    if !stmt.trim().is_empty() {
                        tx.inner().sql().exec(stmt, None).map_err(js_error)?;
                    }
                }
                tx.inner()
                    .sql()
                    .exec(&set.record_migration_sql(migration), None)
                    .map_err(js_error)?;
                applied.push(migration.tag().to_string());
            }
            Ok(applied)
        })?;
        Ok(drizzle_migrations::MigrateOutcome::Applied { tags: applied })
    }
}

#[derive(serde::Deserialize)]
struct AppliedName {
    name: String,
}

fn durable_applied_names_before_migration_table_write(
    conn: &SqlStorage,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<Vec<String>> {
    let table_name = set.table_name().replace('\'', "''");
    let columns = conn
        .exec(
            &format!("SELECT name FROM pragma_table_info('{}')", table_name),
            None,
        )
        .map_err(js_error)?;

    #[derive(serde::Deserialize)]
    struct ColumnName {
        name: String,
    }

    let columns: Vec<ColumnName> = columns.to_array().map_err(js_error)?;
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    if columns.iter().any(|column| column.name == "name") {
        return conn
            .exec(&set.applied_names_sql(), None)
            .map_err(js_error)?
            .to_array::<AppliedName>()
            .map(|rows| rows.into_iter().map(|row| row.name).collect())
            .map_err(js_error);
    }

    #[derive(serde::Deserialize)]
    struct LegacyRow {
        id: Option<i64>,
        hash: String,
        created_at: i64,
    }

    let legacy = conn
        .exec(
            &format!(
                "SELECT id, hash, created_at FROM {} ORDER BY id ASC",
                set.table_ident_sql()
            ),
            None,
        )
        .map_err(js_error)?;
    let applied = legacy
        .to_array::<LegacyRow>()
        .map_err(js_error)?
        .into_iter()
        .map(|row| drizzle_migrations::AppliedMigrationMetadata {
            id: row.id,
            hash: row.hash,
            created_at: row.created_at,
        })
        .collect::<Vec<_>>();
    drizzle_migrations::match_applied_migration_metadata(set.all(), &applied)
        .map(|rows| rows.into_iter().map(|row| row.name).collect())
        .map_err(js_error)
}

fn ensure_durable_migration_table(
    conn: &SqlStorage,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<()> {
    conn.exec(&set.create_table_sql(), None).map_err(js_error)?;

    // A tracking table without a `name` column is in drizzle-kit's older format
    // (hash and created_at only) and gets the missing columns.
    let table_name = set.table_name().replace('\'', "''");
    let pragma_sql = format!("SELECT name FROM pragma_table_info('{}')", table_name);
    let cols_cursor = conn.exec(&pragma_sql, None).map_err(js_error)?;

    #[derive(serde::Deserialize)]
    struct ColName {
        name: String,
    }
    let col_rows: Vec<ColName> = cols_cursor.to_array().map_err(js_error)?;
    if col_rows.iter().any(|c| c.name == "name") {
        return Ok(());
    }

    #[derive(serde::Deserialize)]
    struct LegacyRow {
        id: Option<i64>,
        hash: String,
        created_at: i64,
    }
    let legacy_cursor = conn
        .exec(
            &format!(
                "SELECT id, hash, created_at FROM {} ORDER BY id ASC",
                set.table_ident_sql()
            ),
            None,
        )
        .map_err(js_error)?;
    let legacy_rows: Vec<LegacyRow> = legacy_cursor.to_array().map_err(js_error)?;
    let applied: Vec<drizzle_migrations::AppliedMigrationMetadata> = legacy_rows
        .into_iter()
        .map(|r| drizzle_migrations::AppliedMigrationMetadata {
            id: r.id,
            hash: r.hash,
            created_at: r.created_at,
        })
        .collect();

    let matched = drizzle_migrations::match_applied_migration_metadata(set.all(), &applied)
        .map_err(js_error)?;

    conn.exec(
        &format!(
            "ALTER TABLE {} ADD COLUMN \"name\" text",
            set.table_ident_sql()
        ),
        None,
    )
    .map_err(js_error)?;
    conn.exec(
        &format!(
            "ALTER TABLE {} ADD COLUMN \"applied_at\" TEXT",
            set.table_ident_sql()
        ),
        None,
    )
    .map_err(js_error)?;
    for row in matched {
        conn.exec(&set.backfill_migration_metadata_sql(&row), None)
            .map_err(js_error)?;
    }
    Ok(())
}

crate::builder::run::query_methods! {
    impl[] DrizzleBuilder<'_>, for<'r> &'r SQLiteRow;
    execute;
    all;
    /// Every row is fetched and decoded before this returns.
    rows;
    /// Rows after the first are ignored; add `.limit(1)` to a query that could
    /// match many.
    get;
}

#[cfg(feature = "query")]
use crate::builder::relational::{DecodeRow, Loaded};

#[cfg(feature = "query")]
crate::builder::relational::relational_finders! {
    impl[Schema] SQLiteValue<'q>, &'db Drizzle<Schema>, for<'r> &'r SQLiteRow
}

#[cfg(feature = "query")]
impl<T, Rels, Cols> common::DrizzlePreparedQuery<'_, DurableStorage, T, Rels, Cols> {
    /// Runs the prepared relational query with `params` bound and returns
    /// every root row with its loaded relations.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub fn find_many<'b, const N: usize>(
        &'b self,
        conn: &DurableStorage,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<Loaded<T, Rels, Cols>>>
    where
        T: drizzle_core::query::QueryTable,
        Cols: for<'r> DecodeRow<T, &'r SQLiteRow>,
        Rels: drizzle_core::query::BuildRow<Cols::Model>,
        Rels::Store: drizzle_core::query::DeserializeStore,
    {
        let (sql, bound) = self.inner.bind(params)?;
        let params: Vec<_> = bound.iter().collect();
        let rows = run::fetch(conn.sql(), sql, &params)?;
        rows.iter().map(Cols::decode::<Rels>).collect()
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
    pub fn find_first<'b, const N: usize>(
        &'b self,
        conn: &DurableStorage,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<Loaded<T, Rels, Cols>>>
    where
        T: drizzle_core::query::QueryTable,
        Cols: for<'r> DecodeRow<T, &'r SQLiteRow>,
        Rels: drizzle_core::query::BuildRow<Cols::Model>,
        Rels::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.find_many(conn, params)?.into_iter().next())
    }
}
