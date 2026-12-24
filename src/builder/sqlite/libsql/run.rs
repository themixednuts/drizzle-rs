//! Runs statements on a database handle or a transaction.

use drizzle_core::{
    SQL,
    error::{QueryContext, Result, ResultExt},
};
use drizzle_sqlite::values::SQLiteValue;
use libsql::{Connection, Row};

use super::Drizzle;
use crate::builder::sqlite::{
    common::{LibsqlCachedStatement, LibsqlStatementCache, is_pragma},
    rows::LibsqlRows as Rows,
};

pub(crate) trait Runner {
    /// The connection, unless the transaction can no longer be used.
    fn conn(&self) -> Result<&Connection>;

    /// Where to keep the statement of the last query. A transaction has none.
    fn cache(&self) -> Option<&LibsqlStatementCache>;
}

impl<Schema> Runner for Drizzle<Schema> {
    fn conn(&self) -> Result<&Connection> {
        Ok(&self.conn)
    }

    fn cache(&self) -> Option<&LibsqlStatementCache> {
        Some(&self.libsql_statement_cache)
    }
}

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

impl LibsqlStatementCache {
    /// The cached statement for `sql`, or a new one.
    ///
    /// It is out of the cache while in use, and only a run that succeeds
    /// stores it back, so a failed statement is never reused.
    async fn statement(
        &self,
        conn: &Connection,
        sql: &str,
    ) -> libsql::Result<LibsqlCachedStatement> {
        if let Some(cached) = self.take(sql) {
            cached.statement.reset();
            return Ok(cached);
        }

        let statement = conn.prepare(sql).await?;
        Ok(LibsqlCachedStatement {
            sql: sql.into(),
            statement,
        })
    }
}

/// A running query, with the statement to store once its rows are read.
struct Running<'c> {
    rows: libsql::Rows,
    cached: Option<(&'c LibsqlStatementCache, LibsqlCachedStatement)>,
}

impl<'c> Running<'c> {
    async fn start(
        conn: &Connection,
        cache: Option<&'c LibsqlStatementCache>,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> libsql::Result<Self> {
        let Some(cache) = cache else {
            let rows = conn.query(sql, params).await?;
            return Ok(Self { rows, cached: None });
        };
        let statement = cache.statement(conn, sql).await?;
        let rows = statement.statement.query(params).await?;
        Ok(Self {
            rows,
            cached: Some((cache, statement)),
        })
    }

    /// Ends the query and keeps its statement for the next one.
    fn finish(self) {
        let Self { rows, cached } = self;
        drop(rows);
        if let Some((cache, statement)) = cached {
            cache.store(statement);
        }
    }
}

fn driver_values(params: &[&SQLiteValue<'_>]) -> Vec<libsql::Value> {
    params.iter().copied().map(Into::into).collect()
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) async fn execute(runner: &impl Runner, query: &SQL<'_, SQLiteValue<'_>>) -> Result<u64> {
    let conn = runner.conn()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let values = driver_values(&params);

    let run = async {
        if let Some(cache) = runner.cache() {
            let cached = cache.statement(conn, &sql).await?;
            let changed = run_statement(&cached.statement, values).await?;
            cache.store(cached);
            Ok(changed)
        } else if query.has_returning() || is_pragma(&sql) {
            run_statement(&conn.prepare(&sql).await?, values).await
        } else {
            conn.execute(&sql, values).await
        }
    };
    run.await.with_query(|| QueryContext::new(&sql, &params))
}

/// Runs a query and decodes every row.
pub(crate) async fn all<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    mut decode: impl FnMut(&Row) -> Result<R>,
) -> Result<Vec<R>> {
    let conn = runner.conn()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut running = Running::start(conn, runner.cache(), &sql, driver_values(&params))
        .await
        .with_query(context)?;
    let mut decoded = Vec::new();
    while let Some(row) = running.rows.next().await.with_query(context)? {
        decoded.push(decode(&row)?);
    }
    running.finish();
    Ok(decoded)
}

/// Runs a query and hands out its rows, each fetched when it is read.
pub(crate) async fn rows<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: fn(&Row) -> Result<R>,
) -> Result<Rows<R>> {
    let conn = runner.conn()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    // The rows can outlive the next query, so they never share its statement.
    let rows = conn
        .query(&sql, driver_values(&params))
        .await
        .with_query(|| QueryContext::new(&sql, &params))?;
    Ok(Rows::new(rows, sql, params.len(), decode))
}

/// Runs a query and decodes its first row.
pub(crate) async fn get<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnOnce(&Row) -> Result<R>,
) -> Result<Option<R>> {
    let conn = runner.conn()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut running = Running::start(conn, runner.cache(), &sql, driver_values(&params))
        .await
        .with_query(context)?;
    let first = running.rows.next().await.with_query(context)?;
    let decoded = first.map(|row| decode(&row)).transpose()?;
    running.finish();
    Ok(decoded)
}
