use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use drizzle_core::error::{QueryContext, ResultExt as _};
use drizzle_core::param::ParamBind;
use drizzle_postgres::values::PostgresValue;
use postgres::{
    Client, Row, Statement,
    types::{ToSql, Type},
};
use smallvec::SmallVec;

use crate::builder::postgres::prepared_common::named::{params as materialize_params, serves};
use crate::builder::postgres::prepared_common::unnamed;
use crate::builder::prepared::{PreparedDriver, PreparedStatement as SharedPreparedStatement};

const STATEMENT_CACHE_CAP: usize = 32;

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);
static REGISTERED_CLIENTS: Mutex<Vec<ClientRegistration>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
struct ClientRegistration {
    client_key: usize,
    client_id: u64,
    // Set by `Drizzle::pooler`: run unnamed statements, cache nothing.
    pooler: bool,
}

pub(crate) fn next_client_id() -> u64 {
    NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn register_client(client: &Client, client_id: u64, pooler: bool) {
    let client_key = client as *const Client as usize;
    let mut registrations = REGISTERED_CLIENTS
        .lock()
        .unwrap_or_else(|err| err.into_inner());

    registrations.retain(|entry| entry.client_id == client_id || entry.client_key != client_key);
    if let Some(entry) = registrations
        .iter_mut()
        .find(|entry| entry.client_id == client_id)
    {
        entry.client_key = client_key;
        entry.pooler = pooler;
    } else {
        registrations.push(ClientRegistration {
            client_key,
            client_id,
            pooler,
        });
    }
}

pub(crate) fn unregister_client(client_id: u64) {
    let mut registrations = REGISTERED_CLIENTS
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    registrations.retain(|entry| entry.client_id != client_id);
}

fn registered_client(client: &Client) -> Option<ClientRegistration> {
    let client_key = client as *const Client as usize;
    let registrations = REGISTERED_CLIENTS
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    registrations
        .iter()
        .find(|entry| entry.client_key == client_key)
        .copied()
}

/// A query prepared for this driver: rendered once, ready to run many times
/// with new placeholder values.
///
/// Made by `.prepare()` on a query builder. It borrows the values embedded in
/// the query; [`into_owned`](SharedPreparedStatement::into_owned) copies them
/// into a `PreparedStatement<'static, ..>` that can be stored.
pub type PreparedStatement<'a, Marker = (), DecodedRow = (), Grouped = ()> =
    SharedPreparedStatement<'a, PostgresValue<'a>, Client, Marker, DecodedRow, Grouped>;

impl PreparedDriver for Client {
    type Cache = StatementCache;
}

#[derive(Clone, Default)]
#[doc(hidden)]
pub struct StatementCache(Arc<Mutex<Vec<CachedStatement>>>);

struct CachedStatement {
    client_id: u64,
    sql: Box<str>,
    param_types: Box<[Type]>,
    statement: Statement,
}

impl CachedStatement {
    /// Whether this statement can run with parameters of `param_types`.
    fn serves(&self, param_types: &[Type]) -> bool {
        serves(&self.param_types, self.statement.params(), param_types)
    }
}

impl std::fmt::Debug for StatementCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatementCache").finish_non_exhaustive()
    }
}

/// Whether `error` rejected a cached statement that no longer fits its
/// session: the schema changed under it ("cached plan must not change result
/// type") or the connection behind it was replaced ("prepared statement ...
/// does not exist"). Both come from planning, before the statement runs.
pub(crate) fn is_stale_statement(error: &postgres::Error) -> bool {
    use postgres::error::SqlState;
    match error.code() {
        Some(code) if *code == SqlState::INVALID_SQL_STATEMENT_NAME => true,
        Some(code) if *code == SqlState::FEATURE_NOT_SUPPORTED => {
            error.as_db_error().is_some_and(|db| {
                db.message()
                    .contains("cached plan must not change result type")
            })
        }
        _ => false,
    }
}

/// Runs `sql` once without caching its statement: an unnamed one on a client
/// in pooler mode, else a statement prepared for this call.
pub(crate) fn query_uncached(
    client: &mut Client,
    sql: &str,
    params: &[&PostgresValue<'_>],
) -> Result<Vec<Row>, postgres::Error> {
    if registered_client(client).is_some_and(|entry| entry.pooler) {
        return client.query_typed(sql, &unnamed::params(params));
    }
    let (param_types, param_refs) = materialize_params(params);
    let statement = client.prepare_typed(sql, &param_types)?;
    client.query(&statement, &param_refs)
}

impl StatementCache {
    /// Runs the statement and returns the number of rows it changed.
    pub(crate) fn execute(
        &self,
        client: &mut Client,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> Result<u64, postgres::Error> {
        let entry = registered_client(client);
        if entry.is_some_and(|entry| entry.pooler) {
            return client.execute_typed(sql, &unnamed::params(params));
        }
        let (param_types, param_refs) = materialize_params(params);
        self.run(entry, client, sql, &param_types, |client, statement| {
            client.execute(statement, &param_refs)
        })
    }

    /// Runs the query and returns its rows.
    pub(crate) fn query(
        &self,
        client: &mut Client,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> Result<Vec<Row>, postgres::Error> {
        let entry = registered_client(client);
        if entry.is_some_and(|entry| entry.pooler) {
            return client.query_typed(sql, &unnamed::params(params));
        }
        let (param_types, param_refs) = materialize_params(params);
        self.run(entry, client, sql, &param_types, |client, statement| {
            client.query(statement, &param_refs)
        })
    }

    /// Runs the query and returns its row, failing on more than one.
    pub(crate) fn query_opt(
        &self,
        client: &mut Client,
        sql: &str,
        params: &[&PostgresValue<'_>],
    ) -> Result<Option<Row>, postgres::Error> {
        let entry = registered_client(client);
        if entry.is_some_and(|entry| entry.pooler) {
            return client.query_typed_opt(sql, &unnamed::params(params));
        }
        let (param_types, param_refs) = materialize_params(params);
        self.run(entry, client, sql, &param_types, |client, statement| {
            client.query_opt(statement, &param_refs)
        })
    }

    /// Runs `run` with the statement for `sql`, cached when `client` is
    /// registered.
    ///
    /// A statement cached before the schema changed, or on a connection that
    /// was replaced, is rejected while planning: it is prepared again and
    /// `run` is retried once.
    fn run<T>(
        &self,
        entry: Option<ClientRegistration>,
        client: &mut Client,
        sql: &str,
        param_types: &[Type],
        mut run: impl FnMut(&mut Client, &Statement) -> Result<T, postgres::Error>,
    ) -> Result<T, postgres::Error> {
        let Some(entry) = entry else {
            let statement = client.prepare_typed(sql, param_types)?;
            return run(client, &statement);
        };
        let statement = self.statement(entry.client_id, client, sql, param_types)?;
        match run(client, &statement) {
            Err(error) if is_stale_statement(&error) => {
                self.evict(entry.client_id, sql, param_types);
                let statement = self.statement(entry.client_id, client, sql, param_types)?;
                run(client, &statement)
            }
            result => result,
        }
    }

    /// Drops the cached statement for `sql`, so the next use prepares it
    /// again.
    fn evict(&self, client_id: u64, sql: &str, param_types: &[Type]) {
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        cache.retain(|cached| {
            !(cached.client_id == client_id
                && cached.sql.as_ref() == sql
                && cached.serves(param_types))
        });
    }

    /// Drops every statement cached for a connection: after its schema
    /// changed, or when the connection itself may be replaced.
    pub(crate) fn clear_client(&self, client_id: u64) {
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        cache.retain(|cached| cached.client_id != client_id);
    }

    fn statement(
        &self,
        client_id: u64,
        client: &mut Client,
        sql: &str,
        param_types: &[Type],
    ) -> Result<Statement, postgres::Error> {
        if let Some(statement) = self.lookup(client_id, sql, param_types) {
            return Ok(statement);
        }
        let statement = client.prepare_typed(sql, param_types)?;
        Ok(self.store(client_id, sql, param_types, statement))
    }

    /// Resolves a statement for a query running inside a transaction.
    ///
    /// Shares the connection's cache rather than keeping a per-transaction one:
    /// a `Statement` is bound to the *session*, not the transaction, and
    /// PostgreSQL does not roll back the prepared-statement catalog. A statement
    /// first prepared inside a transaction therefore stays valid after that
    /// transaction commits, rolls back, or rolls back to a savepoint, so later
    /// transactions and the connection runner reuse the same Parse.
    pub(crate) fn transaction_statement(
        &self,
        client_id: u64,
        tx: &mut postgres::Transaction<'_>,
        sql: &str,
        param_types: &[Type],
    ) -> Result<Statement, postgres::Error> {
        if let Some(statement) = self.lookup(client_id, sql, param_types) {
            return Ok(statement);
        }
        let statement = tx.prepare_typed(sql, param_types)?;
        Ok(self.store(client_id, sql, param_types, statement))
    }

    fn lookup(&self, client_id: u64, sql: &str, param_types: &[Type]) -> Option<Statement> {
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let pos = cache.iter().position(|cached| {
            cached.client_id == client_id
                && cached.sql.as_ref() == sql
                && cached.serves(param_types)
        })?;
        let cached = cache.remove(pos);
        let statement = cached.statement.clone();
        cache.insert(0, cached);
        Some(statement)
    }

    /// Inserts `statement` unless a concurrent caller already cached this key,
    /// in which case the already-cached statement wins and is returned.
    fn store(
        &self,
        client_id: u64,
        sql: &str,
        param_types: &[Type],
        statement: Statement,
    ) -> Statement {
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(pos) = cache.iter().position(|cached| {
            cached.client_id == client_id
                && cached.sql.as_ref() == sql
                && cached.serves(param_types)
        }) {
            let cached = cache.remove(pos);
            let statement = cached.statement.clone();
            cache.insert(0, cached);
            return statement;
        }
        cache.insert(
            0,
            CachedStatement {
                client_id,
                sql: sql.into(),
                param_types: param_types.into(),
                statement: statement.clone(),
            },
        );
        cache.truncate(STATEMENT_CACHE_CAP);
        statement
    }
}

impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
    /// Binds `params` and runs the statement, returning the number of rows it
    /// changed.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra), or the
    /// database error when the statement fails.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    pub fn execute<'b, const N: usize>(
        &'b self,
        client: &mut Client,
        params: [ParamBind<'b, PostgresValue<'b>>; N],
    ) -> drizzle_core::error::Result<u64> {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.prepared", "sync.execute");
        let (sql_str, params) = self.bind(params)?;
        let params_refs: SmallVec<[&PostgresValue<'_>; 8]> = params.iter().collect();

        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.prepared", "sync.execute.db");
        let context = || QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>());
        let result = self.cache.execute(client, sql_str, &params_refs);
        result.with_query(context)
    }

    /// Binds `params`, runs the query, and decodes every row into `T`.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra), the database
    /// error when the query fails, or a decode error when a row does not fit
    /// `T`.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `all`.
    pub fn all<'b, T, Proof, const N: usize>(
        &'b self,
        client: &mut Client,
        params: [ParamBind<'b, PostgresValue<'b>>; N],
    ) -> drizzle_core::error::Result<Vec<T>>
    where
        for<'r> Marker: drizzle_core::row::DecodeQuery<&'r Row, DecodedRow, T, Grouped, Proof>,
    {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.prepared", "sync.all");
        let (sql_str, params) = self.bind(params)?;
        let params_refs: SmallVec<[&PostgresValue<'_>; 8]> = params.iter().collect();

        let context = || QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>());
        let result = self.cache.query(client, sql_str, &params_refs);
        let rows = result.with_query(context)?;

        let mut results = Vec::with_capacity(rows.len());
        // Consume rows by value so each decoded row can be dropped immediately.
        // Iterating by reference keeps the full row buffer live for the entire decode pass.
        for row in rows {
            results.push(<Marker as drizzle_core::row::DecodeSelectedRef<&Row, T>>::decode(&row)?);
        }

        Ok(results)
    }

    /// Binds `params`, runs the query, and decodes its single row into `T`.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
    /// statement's placeholders (missing, duplicated, or extra), an error
    /// when the query returns several rows or fails, or
    /// a decode error when the row does not fit `T`.
    ///
    /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
    ///
    /// # Compile-time checks
    ///
    /// The same checks as the query builder's `get`.
    pub fn get<'b, T, Proof, const N: usize>(
        &'b self,
        client: &mut Client,
        params: [ParamBind<'b, PostgresValue<'b>>; N],
    ) -> drizzle_core::error::Result<Option<T>>
    where
        for<'r> Marker: drizzle_core::row::DecodeQuery<&'r Row, DecodedRow, T, Grouped, Proof>,
    {
        #[cfg(feature = "profiling")]
        drizzle_core::drizzle_profile_scope!("postgres.prepared", "sync.get");
        let (sql_str, params) = self.bind(params)?;
        let params_refs: SmallVec<[&PostgresValue<'_>; 8]> = params.iter().collect();

        let context = || QueryContext::new(sql_str, &params.iter().collect::<Vec<_>>());
        let result = self.cache.query_opt(client, sql_str, &params_refs);
        let row = result.with_query(context)?;
        row.map(|row| <Marker as drizzle_core::row::DecodeSelectedRef<&Row, T>>::decode(&row))
            .transpose()
    }
}
