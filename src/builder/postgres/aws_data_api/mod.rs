//! AWS Aurora Serverless Data API driver.
//!
//! Builds on [`aws_sdk_rdsdata::Client`] (HTTP-based, not Postgres wire
//! protocol). Rows are returned as pre-decoded [`Field`] enums; each request
//! threads `resourceArn`/`secretArn` (and optionally `database` + a
//! `transactionId` from [`Transaction`]). See [`drizzle_postgres::aws_data_api`]
//! for `Row` decode details.
//!
//! # Quick start
//!
//! ```no_run
//! # use drizzle::postgres::prelude::*;
//! # use drizzle::postgres::aws::Drizzle;
//! # #[PostgresTable] struct User { #[column(serial, primary)] id: i32, name: String }
//! # #[derive(PostgresSchema)] struct S { user: User }
//! # #[tokio::main] async fn main() -> drizzle::Result<()> {
//! let config = ::aws_config::load_from_env().await;
//! let client = ::aws_sdk_rdsdata::Client::new(&config);
//!
//! let (db, S { user }) = Drizzle::new(
//!     client,
//!     "arn:aws:rds:us-east-1:123:cluster:my-cluster",
//!     "arn:aws:secretsmanager:us-east-1:123:secret:my-secret",
//!     Some("mydb"),
//! );
//!
//! db.insert(user).values([InsertUser::new("Alice")]).execute().await?;
//! let users: Vec<SelectUser> = db.select(()).from(user).all().await?;
//! # Ok(()) }
//! ```
//!
//! # Statement caching
//!
//! Not applicable. The RDS Data API has no client-side prepare: its whole
//! operation set is `ExecuteStatement`, `BatchExecuteStatement`, and the three
//! transaction verbs. Every call ships SQL text over HTTP and there is no
//! statement handle to hold on to, so unlike the wire-protocol Postgres
//! drivers there is no Parse round trip for a cache to remove.
//!
//! This driver also has no `prepare()`, for the same reason — there would be
//! nothing for the returned statement to reuse beyond the rendered SQL.

use std::sync::Arc;

use aws_sdk_rdsdata::Client;
use aws_sdk_rdsdata::types::{ColumnMetadata, SqlParameter};
use drizzle_core::dialect::ParamStyle;
use drizzle_core::error::{DrizzleError, QueryContext, ResultExt};
use drizzle_postgres::aws_data_api::{Row, encode_param, row_from_parts};
use drizzle_postgres::builder::{DeleteInitial, InsertInitial, SelectInitial, UpdateInitial};
use drizzle_postgres::traits::PostgresTable;
use drizzle_postgres::transaction::TransactionConfig;
use drizzle_postgres::values::PostgresValue;
use smallvec::SmallVec;

use drizzle_postgres::builder::{
    self, QueryBuilder, delete::DeleteBuilder, insert::InsertBuilder, select::SelectBuilder,
    update::UpdateBuilder,
};

use crate::builder::postgres::common;
use crate::builder::postgres::rows::DecodeRows;
use crate::builder::postgres::run::awaited as run;
use crate::transaction::postgres::aws_data_api::Transaction;

/// A query attached to a [`Drizzle`] handle, ready to run with `.execute()`,
/// `.all()`, `.get()`, or `.rows()`.
pub type DrizzleBuilder<'a, Schema, Builder, State> =
    common::DrizzleBuilder<'a, &'a Drizzle<Schema>, Schema, Builder, State>;

/// Rows returned by `.rows()`: fetched up front, decoded as you iterate.
pub type Rows<R> = DecodeRows<Row, R>;

// =============================================================================
// Drizzle
// =============================================================================

/// The Aurora Data API database handle: an [`aws_sdk_rdsdata::Client`], the
/// cluster and secret ARNs every request names, and the schema's table
/// handles.
///
/// Create it with [`Drizzle::new`], then build queries with `select`,
/// `insert`, `update`, and `delete`. It is cheap to clone and share across
/// tasks.
#[derive(Debug, Clone)]
pub struct Drizzle<Schema = ()> {
    client: Client,
    resource_arn: Arc<str>,
    secret_arn: Arc<str>,
    database: Option<Arc<str>>,
    schema: Schema,
}

impl<Schema: Default> Drizzle<Schema> {
    /// Creates a handle that sends requests through `client` to the cluster
    /// `resource_arn`, authenticating with the Secrets Manager secret
    /// `secret_arn`, and optionally naming a default `database`.
    ///
    /// Returns `(Drizzle, Schema)` like every other driver, with the schema
    /// built by `Default`. The pattern that destructures the schema usually
    /// names its type; when nothing else does, put it on the call:
    /// `Drizzle::<Schema>::new(...)`.
    #[inline]
    pub fn new(
        client: Client,
        resource_arn: impl Into<Arc<str>>,
        secret_arn: impl Into<Arc<str>>,
        database: Option<impl Into<Arc<str>>>,
    ) -> (Self, Schema) {
        let drizzle = Self {
            client,
            resource_arn: resource_arn.into(),
            secret_arn: secret_arn.into(),
            database: database.map(Into::into),
            schema: Schema::default(),
        };
        (drizzle, Schema::default())
    }
}

impl<S> AsRef<Self> for Drizzle<S> {
    #[inline]
    fn as_ref(&self) -> &Self {
        self
    }
}

impl<Schema> Drizzle<Schema> {
    /// Returns the wrapped AWS SDK client.
    #[inline]
    pub const fn client(&self) -> &Client {
        &self.client
    }

    /// Returns the ARN of the Aurora cluster requests go to.
    #[inline]
    pub fn resource_arn(&self) -> &str {
        &self.resource_arn
    }

    /// Returns the ARN of the Secrets Manager secret holding the credentials.
    #[inline]
    pub fn secret_arn(&self) -> &str {
        &self.secret_arn
    }

    /// Returns the default database name, if one was given.
    #[inline]
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    /// Returns the schema value this handle was created with.
    #[inline]
    pub const fn schema(&self) -> &Schema {
        &self.schema
    }

    common::postgres_start_methods!(&'db Self);

    crate::builder::run::statement_methods! {
        async PostgresValue, for<'r> &'r Row;
        execute;
        all;
        /// Every row is fetched before this returns, and decoded when it is read.
        rows;
        /// Rows after the first are ignored; add `.limit(1)` to a query that could
        /// match many.
        get;
    }

    crate::builder::postgres::common::postgres_setting_method! { @define
        /// Reads a [`setting`](crate::postgres::setting) with `.get()`.
        ///
        /// Changing one needs a transaction: the Data API runs each statement
        /// on whichever connection is free.
        ///
        /// # Errors
        ///
        /// Returns an error when the request fails or the value cannot be
        /// decoded.
        [async] SessionStatement, LocalStatement => awaited
    }

    /// Runs the async closure `f` inside a transaction and returns its value.
    ///
    /// The transaction commits when `f` returns `Ok` and rolls back when it
    /// returns `Err`. It starts with the Data API's `BeginTransaction` call;
    /// the isolation level, access mode, and `DEFERRABLE` from `config` are
    /// applied with a `SET TRANSACTION` statement. If the future is dropped
    /// before it finishes, dropping the transaction schedules a best-effort
    /// rollback on the current Tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns the error from `f`, or an error when beginning, configuring,
    /// committing, or rolling back fails. When the rollback after an `Err`
    /// also fails, both errors are reported together.
    pub async fn transaction<F, R>(
        &self,
        config: impl Into<TransactionConfig>,
        f: F,
    ) -> drizzle_core::error::Result<R>
    where
        Schema: Copy,
        F: AsyncFnOnce(&Transaction<Schema>) -> drizzle_core::error::Result<R>,
    {
        let config = config.into();
        drizzle_core::drizzle_trace_tx!("begin", "postgres.aws_data_api");

        let mut begin = self
            .client
            .begin_transaction()
            .resource_arn(self.resource_arn.as_ref())
            .secret_arn(self.secret_arn.as_ref());
        if let Some(db) = self.database.as_deref() {
            begin = begin.database(db);
        }
        let begin_out = begin
            .send()
            .await
            .map_err(|e| aws_error("begin_transaction", &e))?;

        let tx_id = begin_out.transaction_id.ok_or_else(|| {
            DrizzleError::TransactionError("AWS Data API: missing transaction_id".into())
        })?;

        let tx = Transaction::new(
            self.client.clone(),
            Arc::clone(&self.resource_arn),
            Arc::clone(&self.secret_arn),
            self.database.as_ref().map(Arc::clone),
            tx_id,
            config,
            self.schema,
        );

        let mut options = Vec::new();
        if let Some(isolation) = config.isolation() {
            options.push(format!("ISOLATION LEVEL {isolation}"));
        }
        if let Some(access) = config.access() {
            options.push(access.to_string());
        }
        if config.is_deferrable() {
            options.push("DEFERRABLE".to_owned());
        }
        let mut preamble = Vec::new();
        if !options.is_empty() {
            preamble.push(format!("SET TRANSACTION {}", options.join(" ")));
        }
        if let Some(snapshot) = config.snapshot() {
            // The id holds only hex digits and `-`, so it is safe to inline.
            preamble.push(format!("SET TRANSACTION SNAPSHOT '{snapshot}'"));
        }
        for statement in preamble {
            if let Err(error) = tx.execute(statement.as_str()).await {
                return Err(match tx.rollback().await {
                    Ok(()) => error,
                    Err(rollback) => crate::transaction::savepoint::cleanup_error(
                        "transaction configuration",
                        error,
                        "rollback",
                        rollback,
                    ),
                });
            }
        }

        match f(&tx).await {
            Ok(value) => {
                drizzle_core::drizzle_trace_tx!("commit", "postgres.aws_data_api");
                tx.commit().await?;
                Ok(value)
            }
            Err(e) => {
                drizzle_core::drizzle_trace_tx!("rollback", "postgres.aws_data_api");
                // Report the callback's error, with a failed rollback attached.
                match tx.rollback().await {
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

    /// Internal helper used by both `Drizzle` and [`Transaction`]: issues a
    /// single `ExecuteStatement` request and returns the raw response.
    pub(crate) async fn run_statement(
        &self,
        sql: &str,
        params: Vec<SqlParameter>,
        transaction_id: Option<&str>,
    ) -> drizzle_core::error::Result<
        aws_sdk_rdsdata::operation::execute_statement::ExecuteStatementOutput,
    > {
        execute_statement_raw(
            &self.client,
            &self.resource_arn,
            &self.secret_arn,
            self.database.as_deref(),
            sql,
            params,
            transaction_id,
        )
        .await
    }
}

// =============================================================================
// Schema bootstrap / migrations
// =============================================================================

impl<Schema> Drizzle<Schema>
where
    Schema: drizzle_core::traits::SQLSchemaImpl + Default,
{
    /// Creates every table, index, and view in the schema.
    ///
    /// The statements run one by one, outside a transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when one of the statements fails; earlier statements
    /// stay applied.
    pub async fn create(&self) -> drizzle_core::error::Result<()> {
        let schema = Schema::default();
        let statements = schema.create_statements()?;
        for statement in statements {
            self.run_statement(&statement, Vec::new(), None::<&str>)
                .await?;
        }
        Ok(())
    }
}

impl<Schema> Drizzle<Schema> {
    /// Applies the migrations that have not run yet.
    ///
    /// Creates the tracking table (and its schema) if needed, then runs the
    /// pending migrations and their tracking rows in a Data API transaction,
    /// under `pg_advisory_xact_lock` so concurrent runs do not overlap.
    ///
    /// `CREATE/DROP INDEX CONCURRENTLY` cannot run in a transaction: the
    /// migrations before such a migration commit first, then it is marked
    /// dirty, runs outside a transaction, and is marked complete, and the
    /// migrations after it run in a new transaction. A failure partway
    /// through leaves the dirty row for `migrate_with_repair`.
    ///
    /// # Errors
    ///
    /// Returns an error when a statement or Data API request fails (the
    /// transaction is rolled back), or when the tracking table holds an
    /// unfinished ("dirty") row left by an interrupted run.
    pub async fn migrate(
        &self,
        migrations: &[drizzle_migrations::Migration],
        tracking: drizzle_migrations::Tracking,
    ) -> drizzle_core::error::Result<drizzle_migrations::MigrateOutcome>
    where
        Schema: Copy,
    {
        let set = drizzle_migrations::Migrations::with_tracking(
            migrations.to_vec(),
            drizzle_types::Dialect::PostgreSQL,
            tracking,
        );

        if let Some(schema_sql) = set.create_schema_sql() {
            self.run_statement(&schema_sql, Vec::new(), None::<&str>)
                .await?;
        }

        self.run_statement(&set.create_table_sql(), Vec::new(), None::<&str>)
            .await?;

        let mut applied = Vec::new();
        loop {
            // Applies pending migrations up to the first one with a
            // `CONCURRENTLY` index, which is marked dirty and returned to run
            // after this transaction commits.
            let (tags, concurrent) = self
                .transaction(TransactionConfig::default(), async |tx| {
                    tx.execute(
                        format!(
                            "SELECT pg_advisory_xact_lock({})",
                            set.postgres_advisory_lock_key()
                        )
                        .as_str(),
                    )
                    .await?;
                    // A migration left half-applied by a non-transactional
                    // runner is recorded with a NULL `applied_at`; stacking more
                    // DDL on top of it would re-run statements that already
                    // landed.
                    let dirty_rows = tx.run_statement(&set.dirty_names_sql(), Vec::new()).await?;
                    let dirty_names = decode_rows(dirty_rows)
                        .into_iter()
                        .map(|row| row.try_get::<String>(0))
                        .collect::<drizzle_core::error::Result<Vec<_>>>()?;
                    if let Some(error) = set.interrupted_migration_error(&dirty_names) {
                        return Err(DrizzleError::Other(error.to_string().into()));
                    }

                    let applied_rows = tx
                        .run_statement(&set.applied_names_sql(), Vec::new())
                        .await?;
                    let applied_names = decode_rows(applied_rows)
                        .into_iter()
                        .map(|row| row.try_get::<String>(0))
                        .collect::<drizzle_core::error::Result<Vec<_>>>()?;

                    let mut tags = Vec::new();
                    for migration in set.pending(&applied_names) {
                        if migration.has_postgres_concurrent_index() {
                            tx.execute(set.record_migration_started_sql(migration).as_str())
                                .await?;
                            return Ok((tags, Some(migration.clone())));
                        }
                        for statement in migration.statements() {
                            if !statement.trim().is_empty() {
                                tx.execute(statement).await?;
                            }
                        }
                        tx.execute(set.record_migration_sql(migration).as_str())
                            .await?;
                        tags.push(migration.tag().to_string());
                    }
                    Ok((tags, None))
                })
                .await?;
            applied.extend(tags);

            let Some(migration) = concurrent else {
                break;
            };
            // `CREATE/DROP INDEX CONCURRENTLY` cannot run in a transaction, so
            // this migration runs autocommit between its dirty marker and the
            // stamp that completes it.
            let mut executed = 0usize;
            for statement in migration.statements() {
                if statement.trim().is_empty() {
                    continue;
                }
                if let Err(error) = self
                    .run_statement(statement, Vec::new(), None::<&str>)
                    .await
                {
                    // Nothing can have been applied yet, so drop the marker
                    // rather than demand a pointless repair.
                    if executed == 0 {
                        let _ = self
                            .run_statement(
                                &set.clear_migration_started_sql(&migration),
                                Vec::new(),
                                None::<&str>,
                            )
                            .await;
                    }
                    return Err(error);
                }
                executed += 1;
            }
            self.run_statement(
                &set.record_migration_finished_sql(&migration),
                Vec::new(),
                None::<&str>,
            )
            .await?;
            applied.push(migration.tag().to_string());
        }

        let outcome = if applied.is_empty() {
            drizzle_migrations::MigrateOutcome::UpToDate
        } else {
            drizzle_migrations::MigrateOutcome::Applied { tags: applied }
        };
        Ok(outcome)
    }
}

// =============================================================================
// Internal helpers
// =============================================================================

/// Encode a flat slice of `&PostgresValue` references as the AWS Data API's
/// [`SqlParameter`] list, using stringified 1-indexed ordinals as parameter
/// names (`"1"`, `"2"`, ...). These line up with the `:1`, `:2`, ... that the
/// builder emits via [`ParamStyle::ColonNumbered`].
pub fn encode_params(params: &[&PostgresValue<'_>]) -> Vec<SqlParameter> {
    params
        .iter()
        .enumerate()
        .map(|(i, v)| encode_param((i + 1).to_string(), v))
        .collect()
}

/// Decode rows from an `ExecuteStatementOutput` into a `Vec<Row>`, sharing the
/// column metadata via an Arc.
pub fn decode_rows(
    out: aws_sdk_rdsdata::operation::execute_statement::ExecuteStatementOutput,
) -> Vec<Row> {
    let metadata: Arc<[ColumnMetadata]> = out
        .column_metadata
        .unwrap_or_default()
        .into_boxed_slice()
        .into();
    out.records
        .unwrap_or_default()
        .into_iter()
        .map(|fields| row_from_parts(fields, Arc::clone(&metadata)))
        .collect()
}

/// Shared low-level executor — used by both the top-level driver and
/// [`Transaction`]. Packages the request building boilerplate and maps SDK
/// errors into [`DrizzleError`].
pub async fn execute_statement_raw(
    client: &Client,
    resource_arn: &str,
    secret_arn: &str,
    database: Option<&str>,
    sql: &str,
    params: Vec<SqlParameter>,
    transaction_id: Option<&str>,
) -> drizzle_core::error::Result<
    aws_sdk_rdsdata::operation::execute_statement::ExecuteStatementOutput,
> {
    let mut req = client
        .execute_statement()
        .resource_arn(resource_arn)
        .secret_arn(secret_arn)
        .sql(sql);
    if let Some(db) = database {
        req = req.database(db);
    }
    if let Some(tx_id) = transaction_id {
        req = req.transaction_id(tx_id);
    }
    if !params.is_empty() {
        req = req.set_parameters(Some(params));
    }
    // Ask for column metadata on every response so Row::column_name works.
    req = req.include_result_metadata(true);

    req.send()
        .await
        .map_err(|e| aws_error("execute_statement", &e))
}

/// Convert an AWS SDK error into a `DrizzleError`. We preserve the service
/// message when available for easier debugging.
pub fn aws_error<E, R>(op: &str, err: &aws_sdk_rdsdata::error::SdkError<E, R>) -> DrizzleError
where
    E: std::error::Error,
{
    use aws_sdk_rdsdata::error::SdkError;
    let msg = match err {
        SdkError::ServiceError(service) => format!("aws {op}: {}", service.err()),
        other => format!("aws {op}: {other}"),
    };
    DrizzleError::Other(msg.into())
}

// =============================================================================
// Builder trailing-impls (execute / all / rows / get via DrizzleBuilder)
// =============================================================================

impl<Schema> run::Runner for Drizzle<Schema> {
    type Row = Row;

    const PARAM_STYLE: ParamStyle = ParamStyle::ColonNumbered;

    async fn run_execute(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<u64> {
        let output = self
            .run_statement(sql, encode_params(params), None)
            .await
            .with_query(|| QueryContext::new(sql, params))?;
        Ok(output.number_of_records_updated.max(0).cast_unsigned())
    }

    async fn run_query(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<Vec<Row>> {
        let output = self
            .run_statement(sql, encode_params(params), None)
            .await
            .with_query(|| QueryContext::new(sql, params))?;
        Ok(decode_rows(output))
    }

    async fn run_query_opt(
        &self,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> drizzle_core::error::Result<Option<Row>> {
        Ok(self.run_query(sql, params).await?.into_iter().next())
    }
}

crate::builder::run::query_methods! {
    async impl[] DrizzleBuilder<'_>, for<'r> &'r Row;
    execute;
    all;
    /// Every row is fetched before this returns, and decoded when it is read.
    rows;
    /// Rows after the first are ignored; add `.limit(1)` to a query that could
    /// match many.
    get;
}
