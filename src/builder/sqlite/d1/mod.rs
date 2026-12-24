//! Cloudflare D1 driver (async, WASM-only).
//!
//! D1 is Cloudflare's serverless SQL database built on SQLite.
//!
//! # Requirements
//!
//! - `target_arch = "wasm32"` — D1 bindings only link inside a Worker runtime.
//! - The `worker` crate with its `d1` feature.
//!
//! Enable the `d1` feature on `drizzle` in your Worker crate:
//!
//! ```toml
//! [dependencies]
//! drizzle = { version = "0.6", features = ["d1", "uuid"] }
//! worker = { version = "0.8", features = ["d1"] }
//! ```
//!
//! # Migrations
//!
//! Run migrations at deploy time with Wrangler, not from the Worker:
//!
//! ```bash
//! wrangler d1 migrations apply <DB_NAME>
//! ```
//!
//! pointed at the migrations directory drizzle-rs generated. The Worker
//! assumes the schema is current and skips runtime migration entirely.
//!
//! [`Drizzle::migrate`] exists for the rare case where the Worker itself
//! provisions a new D1 (e.g. tenant-per-database); see that method's docs.
//!
//! # Quick start
//!
//! ```ignore
//! use drizzle::sqlite::prelude::*;
//! use drizzle::sqlite::d1::Drizzle;
//! use worker::{event, Context, Env, Request, Response};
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
//! #[event(fetch)]
//! async fn fetch(_req: Request, env: Env, _ctx: Context) -> worker::Result<Response> {
//!     // Schema is assumed current — applied out-of-band via wrangler.
//!     let d1 = env.d1("DB")?;
//!     let (db, AppSchema { user }) = Drizzle::new(d1);
//!
//!     // `worker::Error` has no `From<drizzle::error::DrizzleError>`, so
//!     // convert drizzle errors before using `?`.
//!     db.insert(user)
//!         .values([InsertUser::new("Alice")])
//!         .execute()
//!         .await
//!         .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!     let users: Vec<SelectUser> = db
//!         .select(())
//!         .from(user)
//!         .all()
//!         .await
//!         .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!
//!     Response::ok(format!("{} users", users.len()))
//! }
//! ```
//!
//! # Notes
//!
//! - **No transactions or savepoints.** D1 does not expose `BEGIN`/`COMMIT`.
//!   Use [`Drizzle::batch`] to submit multiple statements as a single atomic
//!   unit — D1 wraps a batch in an implicit transaction.
//! - **The query builder reads rows by position**, as on the native drivers, so
//!   joined tables may share column names. A row type is a generated `Select*`
//!   model, a tuple of the selected columns, or a type deriving
//!   [`SQLiteFromRow`](crate::sqlite::SQLiteFromRow).
//! - **Integers are limited to ±2^53.** Parameters and results travel as
//!   JavaScript numbers. Binding or reading a larger integer is an error, so
//!   it is never silently rounded. Store such values as TEXT.
//!
//! # Statement caching
//!
//! This driver does not keep a statement cache, and there is nothing useful to
//! cache. `D1Database::prepare` does not parse anything: it builds a JS
//! statement object inside the Worker, and the SQL text still crosses the HTTP
//! boundary to D1 on every `run`/`all`/`first`. The parse happens server side,
//! per request, and D1 hands back no handle that would let a later call skip
//! it.
//!
//! Caching `D1PreparedStatement` values would therefore save a JS object
//! allocation and nothing else, while adding a per-connection map to a type
//! that is not `Send`/`Sync`. Batch multiple statements with
//! [`Drizzle::batch`] instead — that removes whole round trips, which is where
//! the cost actually is.

pub(crate) mod prepared;
pub(crate) mod run;

use ::worker::{D1Database, D1PreparedStatement};
use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_core::prepared::prepare_render;
use drizzle_core::traits::ToSQL;

#[cfg(feature = "sqlite")]
use drizzle_sqlite::{
    builder::{self, QueryBuilder},
    row::SQLiteRow,
    values::SQLiteValue,
};

crate::drizzle_prepare_impl!();

use crate::builder::sqlite::common;
use crate::builder::sqlite::js::js_error;
use crate::builder::sqlite::rows::Rows;
use run::{d1_error, prepare, succeeded};

/// The D1 database handle: a Cloudflare D1 binding
/// ([`worker::D1Database`]) plus the schema's table handles.
///
/// Create it with `Drizzle::new(env.d1("DB")?)`, then build queries with
/// `select`, `insert`, `update`, and `delete`.
pub type Drizzle<Schema = ()> = common::Drizzle<D1Database, Schema>;
/// A query attached to a [`Drizzle`] handle, ready to run with `.execute()`,
/// `.all()`, `.get()`, or `.rows()`.
pub type DrizzleBuilder<'a, Schema, Builder, State> =
    common::DrizzleBuilder<'a, common::Drizzle<D1Database, Schema>, Schema, Builder, State>;

// A Worker reads integers as JavaScript numbers, exact only up to 2^53. The
// base row therefore arrives as one JSON `"__base"` column, with BLOBs
// hex-encoded, like each relation's `"__rel_<name>"` column.
#[cfg(feature = "query")]
impl common::QueryRowFormat for D1Database {
    const WRAP_BASE_JSON: bool = true;
}

impl<Schema> common::Drizzle<D1Database, Schema> {
    crate::builder::run::statement_methods! {
        async SQLiteValue, for<'r> &'r SQLiteRow;
        execute;
        all;
        /// Every row is fetched and decoded before this returns.
        rows;
        /// Rows after the first are ignored; add `.limit(1)` to a query that could
        /// match many.
        get;
    }

    crate::builder::sqlite::common::sqlite_pragma_method! { @define
        /// Runs a [`pragma`](crate::sqlite::pragma) and returns its typed
        /// result.
        ///
        /// D1 allows a [subset of PRAGMAs][d1], and one that changes a setting
        /// ends with its request. To apply it to other statements, put it first
        /// in a [`batch`](Self::batch), such as
        /// [`DEFER_FOREIGN_KEYS.set(true)`](crate::sqlite::pragma::DEFER_FOREIGN_KEYS).
        ///
        /// [d1]: https://developers.cloudflare.com/d1/sql-api/sql-statements/#compatible-pragma-statements
        ///
        /// # Errors
        ///
        /// Returns an error when D1 rejects the PRAGMA or its result cannot be
        /// decoded.
        [async] [.await] PragmaStatement
    }

    /// Runs several statements as one D1 batch, which D1 applies atomically:
    /// when one statement fails, the whole batch is rolled back.
    ///
    /// This is D1's replacement for a transaction, since Workers cannot issue
    /// `BEGIN`/`COMMIT`. Row results are discarded.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::Other`] when binding a statement fails or D1
    /// rejects the batch.
    pub async fn batch<'a, I, T>(&'a self, statements: I) -> drizzle_core::error::Result<()>
    where
        I: IntoIterator<Item = T>,
        T: ToSQL<'a, SQLiteValue<'a>>,
    {
        let prepared: Vec<D1PreparedStatement> = statements
            .into_iter()
            .map(|query| {
                let sql = query.to_sql();
                let (sql, params) = sql.build();
                prepare(&self.conn, &sql, &params).with_query(|| QueryContext::new(&sql, &params))
            })
            .collect::<drizzle_core::error::Result<_>>()?;

        let results = self.conn.batch(prepared).await.map_err(d1_error)?;

        for r in &results {
            if !r.success() {
                return Err(DrizzleError::Other(
                    r.error().unwrap_or_else(|| "D1 batch failed".into()).into(),
                ));
            }
        }
        Ok(())
    }
}

impl<Schema> Drizzle<Schema>
where
    Schema: drizzle_core::traits::SQLSchemaImpl + Default,
{
    /// Creates every table, index, and view in the schema.
    ///
    /// The `CREATE` statements run as one atomic [`D1Database::batch`].
    ///
    /// # Errors
    ///
    /// Returns an error when the schema's statements cannot be generated or
    /// D1 rejects the batch.
    pub async fn create(&self) -> drizzle_core::error::Result<()> {
        let schema = Schema::default();
        let stmts: Vec<String> = schema.create_statements()?.collect();
        if stmts.is_empty() {
            return Ok(());
        }
        let prepared: Vec<D1PreparedStatement> =
            stmts.into_iter().map(|s| self.conn.prepare(s)).collect();
        let results = self.conn.batch(prepared).await.map_err(d1_error)?;
        for r in &results {
            if !r.success() {
                return Err(DrizzleError::Other(
                    r.error()
                        .unwrap_or_else(|| "D1 create batch failed".into())
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

impl<Schema> common::Drizzle<D1Database, Schema> {
    /// Applies the migrations that have not run yet.
    ///
    /// Creates the tracking table if needed, then runs every pending
    /// migration's statements and its tracking row as one atomic D1 batch.
    ///
    /// # Prefer deploy-time migration
    ///
    /// For D1, running migrations at runtime is usually the wrong choice —
    /// every cold start pays a round-trip to check the tracking table, and
    /// concurrent cold starts on a fresh database can race. Apply migrations
    /// from your deploy pipeline instead:
    ///
    /// ```bash
    /// wrangler d1 migrations apply <DB_NAME>
    /// ```
    ///
    /// Reach for this method only when the Worker itself provisions new
    /// databases (e.g. tenant-per-database setups). Gate it so it runs at
    /// most once per database rather than on every request.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::UnsupportedMigrationExecution`] when a pending
    /// migration suspends foreign keys (`PRAGMA foreign_keys=OFF`, as table
    /// rebuilds do), which D1 cannot run, and an error when the tracking table
    /// holds an unfinished ("dirty") row or the batch fails.
    pub async fn migrate(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome> {
        let set = drizzle_migrations::Migrations::with_tracking(
            migrations.to_vec(),
            drizzle_types::Dialect::SQLite,
            tracking,
        );

        let applied_before_table_write =
            d1_applied_names_before_migration_table_write(&self.conn, &set).await?;
        super::reject_foreign_key_suspending_migrations(
            set.pending(&applied_before_table_write),
            "D1",
        )?;
        ensure_d1_migration_table(&self.conn, &set).await?;

        // A D1 batch is atomic, so this path never writes a dirty marker
        // itself — but the same database may have been migrated by a
        // non-transactional runner (the CLI's HTTP path, another driver), so
        // refuse to stack migrations on top of an unfinished one.
        let dirty = self
            .conn
            .prepare(set.dirty_names_sql())
            .all()
            .await
            .map_err(d1_error)?;
        let dirty_names: Vec<String> = dirty
            .results::<AppliedName>()
            .map_err(d1_error)?
            .into_iter()
            .map(|r| r.name)
            .collect();
        if let Some(error) = set.interrupted_migration_error(&dirty_names) {
            return Err(DrizzleError::Other(error.to_string().into()));
        }

        // Read already-applied migration names
        let applied = self
            .conn
            .prepare(set.applied_names_sql())
            .all()
            .await
            .map_err(d1_error)?;

        let applied_names: Vec<String> = applied
            .results::<AppliedName>()
            .map_err(d1_error)?
            .into_iter()
            .map(|r| r.name)
            .collect();

        let pending: Vec<_> = set.pending(&applied_names).collect();
        if pending.is_empty() {
            return Ok(drizzle_migrations::MigrateOutcome::UpToDate);
        }
        super::reject_foreign_key_suspending_migrations(pending.iter().copied(), "D1")?;

        // Build all statements (DDL + tracking insert) into a single batch.
        let mut batch: Vec<D1PreparedStatement> = Vec::new();
        let mut applied_tags = Vec::with_capacity(pending.len());
        for migration in &pending {
            for stmt in migration.statements() {
                if !stmt.trim().is_empty() {
                    batch.push(self.conn.prepare(stmt));
                }
            }
            batch.push(self.conn.prepare(set.record_migration_sql(migration)));
            applied_tags.push(migration.tag().to_string());
        }

        let results = match self.conn.batch(batch).await {
            Ok(results) => results,
            Err(error) => {
                if d1_migrations_are_applied(&self.conn, &set, &pending).await? {
                    return Ok(drizzle_migrations::MigrateOutcome::UpToDate);
                }
                return Err(DrizzleError::Other(error.to_string().into()));
            }
        };
        for r in &results {
            if !r.success() {
                if d1_migrations_are_applied(&self.conn, &set, &pending).await? {
                    return Ok(drizzle_migrations::MigrateOutcome::UpToDate);
                }
                return Err(DrizzleError::Other(
                    r.error()
                        .unwrap_or_else(|| "D1 migration batch failed".into())
                        .into(),
                ));
            }
        }
        Ok(drizzle_migrations::MigrateOutcome::Applied { tags: applied_tags })
    }
}

#[derive(serde::Deserialize)]
struct AppliedName {
    name: String,
}

async fn d1_applied_names_before_migration_table_write(
    conn: &D1Database,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<Vec<String>> {
    let table_name = set.table_name().replace('\'', "''");
    let columns = conn
        .prepare(format!(
            "SELECT name FROM pragma_table_info('{}')",
            table_name
        ))
        .all()
        .await
        .map_err(d1_error)?;

    #[derive(serde::Deserialize)]
    struct ColumnName {
        name: String,
    }

    let columns: Vec<ColumnName> = columns.results().map_err(d1_error)?;
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    if columns.iter().any(|column| column.name == "name") {
        let applied = conn
            .prepare(set.applied_names_sql())
            .all()
            .await
            .map_err(d1_error)?;
        return applied
            .results::<AppliedName>()
            .map(|rows| rows.into_iter().map(|row| row.name).collect())
            .map_err(d1_error);
    }

    #[derive(serde::Deserialize)]
    struct LegacyRow {
        id: Option<i64>,
        hash: String,
        created_at: i64,
    }

    let legacy = conn
        .prepare(format!(
            "SELECT id, hash, created_at FROM {} ORDER BY id ASC",
            set.table_ident_sql()
        ))
        .all()
        .await
        .map_err(d1_error)?;
    let applied = legacy
        .results::<LegacyRow>()
        .map_err(d1_error)?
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

async fn d1_migrations_are_applied(
    conn: &D1Database,
    set: &drizzle_migrations::Migrations,
    migrations: &[&drizzle_migrations::Migration],
) -> drizzle_core::error::Result<bool> {
    let applied = conn
        .prepare(set.applied_names_sql())
        .all()
        .await
        .map_err(d1_error)?;
    let names = applied
        .results::<AppliedName>()
        .map_err(d1_error)?
        .into_iter()
        .map(|record| record.name)
        .collect::<std::collections::HashSet<_>>();
    Ok(migrations
        .iter()
        .all(|migration| names.contains(migration.name())))
}

async fn ensure_d1_migration_table(
    conn: &D1Database,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<()> {
    let created = conn
        .prepare(set.create_table_sql())
        .run()
        .await
        .map_err(d1_error)?;
    if !created.success() {
        return Err(DrizzleError::Other(
            created
                .error()
                .unwrap_or_else(|| "D1 migration-table creation failed".into())
                .into(),
        ));
    }

    // Check whether the `name` column already exists — if yes, nothing else to
    // do. Otherwise we need to upgrade the legacy (hash, created_at)-only
    // tracking table.
    let table_name = set.table_name().replace('\'', "''");
    let pragma_sql = format!("SELECT name FROM pragma_table_info('{}')", table_name);
    let cols = conn.prepare(pragma_sql).all().await.map_err(d1_error)?;

    #[derive(serde::Deserialize)]
    struct ColName {
        name: String,
    }
    let col_rows: Vec<ColName> = cols.results().map_err(d1_error)?;
    if col_rows.iter().any(|c| c.name == "name") {
        ensure_d1_migration_name_index(conn, set).await?;
        return Ok(());
    }

    // Legacy upgrade: load existing rows, match them to local migrations, then
    // ALTER TABLE + backfill, all in a single batch for atomicity.
    #[derive(serde::Deserialize)]
    struct LegacyRow {
        id: Option<i64>,
        hash: String,
        created_at: i64,
    }
    let legacy = conn
        .prepare(format!(
            "SELECT id, hash, created_at FROM {} ORDER BY id ASC",
            set.table_ident_sql()
        ))
        .all()
        .await
        .map_err(d1_error)?;
    let legacy_rows: Vec<LegacyRow> = legacy.results().map_err(d1_error)?;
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

    let mut batch: Vec<D1PreparedStatement> = Vec::new();
    batch.push(conn.prepare(format!(
        "ALTER TABLE {} ADD COLUMN \"name\" text",
        set.table_ident_sql()
    )));
    batch.push(conn.prepare(format!(
        "ALTER TABLE {} ADD COLUMN \"applied_at\" TEXT",
        set.table_ident_sql()
    )));
    for row in matched {
        batch.push(conn.prepare(set.backfill_migration_metadata_sql(&row)));
    }

    let results = conn.batch(batch).await.map_err(d1_error)?;
    for r in &results {
        if !r.success() {
            return Err(DrizzleError::Other(
                r.error()
                    .unwrap_or_else(|| "D1 migration upgrade batch failed".into())
                    .into(),
            ));
        }
    }
    ensure_d1_migration_name_index(conn, set).await?;
    Ok(())
}

async fn ensure_d1_migration_name_index(
    conn: &D1Database,
    set: &drizzle_migrations::Migrations,
) -> drizzle_core::error::Result<()> {
    if let Some(sql) = set.create_name_unique_index_sql() {
        let result = conn.prepare(sql).run().await.map_err(d1_error)?;
        if !result.success() {
            return Err(DrizzleError::Other(
                result
                    .error()
                    .unwrap_or_else(|| "D1 migration-name index creation failed".into())
                    .into(),
            ));
        }
    }
    Ok(())
}

// =============================================================================
// Terminal methods on DrizzleBuilder (execute / all / get)
// =============================================================================

crate::builder::run::query_methods! {
    async impl[] DrizzleBuilder<'_>, for<'r> &'r SQLiteRow;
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
    async impl[Schema] SQLiteValue<'q>, &'db Drizzle<Schema>, for<'r> &'r SQLiteRow
}

#[cfg(feature = "query")]
impl<T, Rels, Cols> common::DrizzlePreparedQuery<'_, D1Database, T, Rels, Cols> {
    /// Runs the prepared relational query with `params` bound and returns
    /// every root row with its loaded relations.
    ///
    /// # Errors
    ///
    /// Returns an error when a placeholder is missing or unknown, when the
    /// query fails, or when a row cannot be decoded.
    pub async fn find_many<'b, const N: usize>(
        &'b self,
        conn: &D1Database,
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
        let rows = run::fetch(conn, sql, &params).await?;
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
    pub async fn find_first<'b, const N: usize>(
        &'b self,
        conn: &D1Database,
        params: [drizzle_core::param::ParamBind<'b, SQLiteValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<Loaded<T, Rels, Cols>>>
    where
        T: drizzle_core::query::QueryTable,
        Cols: for<'r> DecodeRow<T, &'r SQLiteRow>,
        Rels: drizzle_core::query::BuildRow<Cols::Model>,
        Rels::Store: drizzle_core::query::DeserializeStore,
    {
        Ok(self.find_many(conn, params).await?.into_iter().next())
    }
}
