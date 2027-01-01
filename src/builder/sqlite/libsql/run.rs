//! Runs statements on a database handle or a transaction.

use drizzle_core::{
    SQL,
    dialect::ParamStyle,
    error::{QueryContext, Result, ResultExt},
};
use drizzle_sqlite::values::SQLiteValue;
use libsql::{Connection, Row};

use super::{
    Drizzle,
    cache::{CachedStatement, LibSQLStatementCache},
};
use crate::builder::sqlite::rows::LibSQLRows as Rows;

/// How statements write placeholders. A libsql server gets the values by
/// position, and refuses that for `:name`.
pub(crate) const PARAM_STYLE: ParamStyle = ParamStyle::Question;

pub(crate) trait Runner {
    /// The connection with its compiled statements, unless the transaction can
    /// no longer be used.
    fn statements(&self) -> Result<Statements<'_>>;
}

impl<Schema> Runner for Drizzle<Schema> {
    fn statements(&self) -> Result<Statements<'_>> {
        Ok(Statements {
            conn: &self.conn,
            cache: &self.libsql_statement_cache,
        })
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

/// A connection with the statements compiled on it.
#[derive(Clone, Copy)]
pub struct Statements<'c> {
    pub(crate) conn: &'c Connection,
    pub(crate) cache: &'c LibSQLStatementCache,
}

impl<'c> Statements<'c> {
    /// Runs a statement and returns the number of rows it changed.
    pub(super) async fn execute(
        self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> libsql::Result<u64> {
        let Self { conn, cache } = self;
        if cache.sends_changes(conn) && returns_no_rows(sql) {
            return conn.execute(sql, params).await;
        }
        let cached = cache.take(conn, sql).await?;
        check_params(&cached.statement, &params)?;
        let changed = run_statement(&cached.statement, params).await?;
        cache.store(conn, cached);
        Ok(changed)
    }

    /// Starts a query.
    pub(super) async fn query(
        self,
        sql: &str,
        params: Vec<libsql::Value>,
    ) -> libsql::Result<Running<'c>> {
        let cached = self.cache.take(self.conn, sql).await?;
        check_params(&cached.statement, &params)?;
        let rows = cached.statement.query(params).await?;
        Ok(Running {
            rows,
            cached: Some((self, cached)),
        })
    }
}

/// Fails when a parameter of `statement` has no value, such as a placeholder
/// that was never bound. SQLite would read it as `NULL`, or as the value of the
/// statement's last run.
fn check_params(statement: &libsql::Statement, params: &[libsql::Value]) -> libsql::Result<()> {
    let expected = statement.parameter_count();
    if params.len() < expected {
        return Err(libsql::Error::Misuse(format!(
            "the statement has {expected} parameters, but only {} have a value",
            params.len()
        )));
    }
    Ok(())
}

/// Whether `sql` is known to return no rows, without compiling it.
fn returns_no_rows(sql: &str) -> bool {
    let keyword = sql.split_ascii_whitespace().next().unwrap_or_default();
    [
        "INSERT", "UPDATE", "DELETE", "REPLACE", "CREATE", "ALTER", "DROP",
    ]
    .iter()
    .any(|change| keyword.eq_ignore_ascii_case(change))
        && !sql
            .as_bytes()
            .windows(b"RETURNING".len())
            .any(|word| word.eq_ignore_ascii_case(b"RETURNING"))
}

/// A running query, with the statement to store once its rows are read.
pub struct Running<'c> {
    rows: libsql::Rows,
    cached: Option<(Statements<'c>, CachedStatement)>,
}

impl Running<'_> {
    /// A query whose statement is not kept.
    pub(super) const fn uncached(rows: libsql::Rows) -> Self {
        Self { rows, cached: None }
    }

    pub(super) async fn next(&mut self) -> libsql::Result<Option<Row>> {
        self.rows.next().await
    }

    /// Ends the query and keeps its statement for the next one.
    pub(super) fn finish(self) {
        let Self { rows, cached } = self;
        drop(rows);
        if let Some((Statements { conn, cache }, cached)) = cached {
            cache.store(conn, cached);
        }
    }
}

fn driver_values(params: &[&SQLiteValue<'_>]) -> Vec<libsql::Value> {
    params.iter().copied().map(Into::into).collect()
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) async fn execute(runner: &impl Runner, query: &SQL<'_, SQLiteValue<'_>>) -> Result<u64> {
    let statements = runner.statements()?;
    let (sql, params) = query.build_with(PARAM_STYLE);
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    statements
        .execute(&sql, driver_values(&params))
        .await
        .with_query(|| QueryContext::new(&sql, &params))
}

/// Runs a query and decodes every row.
pub(crate) async fn all<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    mut decode: impl FnMut(&Row) -> Result<R>,
) -> Result<Vec<R>> {
    let statements = runner.statements()?;
    let (sql, params) = query.build_with(PARAM_STYLE);
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut running = statements
        .query(&sql, driver_values(&params))
        .await
        .with_query(context)?;
    let mut decoded = Vec::new();
    while let Some(row) = running.next().await.with_query(context)? {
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
    let Statements { conn, .. } = runner.statements()?;
    let (sql, params) = query.build_with(PARAM_STYLE);
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    // The rows can outlive the next query, so they never share its statement.
    let values = driver_values(&params);
    let rows = async {
        let statement = conn.prepare(&sql).await?;
        check_params(&statement, &values)?;
        statement.query(values).await
    }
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
    let statements = runner.statements()?;
    let (sql, params) = query.build_with(PARAM_STYLE);
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut running = statements
        .query(&sql, driver_values(&params))
        .await
        .with_query(context)?;
    let first = running.next().await.with_query(context)?;
    let decoded = first.map(|row| decode(&row)).transpose()?;
    running.finish();
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::returns_no_rows;

    #[test]
    fn a_query_or_returning_can_return_rows() {
        for sql in [
            "INSERT INTO t VALUES (?)",
            " update t SET a = ?",
            "DELETE FROM t",
            "CREATE TABLE t (a)",
        ] {
            assert!(returns_no_rows(sql), "{sql}");
        }
        for sql in [
            "",
            "SELECT 1",
            "/* tag */ SELECT 1",
            "PRAGMA foreign_keys = ON",
            "WITH c AS (SELECT 1) DELETE FROM t",
            "DELETE FROM t RETURNING id",
            "delete from t returning id",
        ] {
            assert!(!returns_no_rows(sql), "{sql}");
        }
    }
}
