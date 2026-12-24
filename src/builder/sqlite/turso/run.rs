//! Runs statements on a database handle or a transaction.

use drizzle_core::{
    SQL,
    error::{DrizzleError, QueryContext, Result, ResultExt},
};
use drizzle_sqlite::values::SQLiteValue;
use turso::{Connection, Row};

use super::{Drizzle, prepared::TursoExecutor};
use crate::builder::sqlite::rows::TursoRows as Rows;

pub(crate) trait Runner {
    type Executor: TursoExecutor;

    /// What to send statements to, unless the transaction can no longer be
    /// used.
    fn executor(&self) -> Result<&Self::Executor>;
}

impl<Schema> Runner for Drizzle<Schema> {
    type Executor = Connection;

    fn executor(&self) -> Result<&Connection> {
        Ok(&self.conn)
    }
}

/// Runs a prepared statement and returns the number of rows it changed.
///
/// A statement with a `RETURNING` clause returns rows, which turso's `execute`
/// rejects. It is stepped to completion instead; the rows it returned are the
/// rows it changed.
pub(crate) async fn run_statement(
    statement: &mut turso::Statement,
    params: Vec<turso::Value>,
) -> turso::Result<u64> {
    if statement.column_count() == 0 {
        return statement.execute(params).await;
    }
    let mut rows = statement.query(params).await?;
    let mut changed = 0;
    while rows.next().await?.is_some() {
        changed += 1;
    }
    Ok(changed)
}

fn driver_values(params: &[&SQLiteValue<'_>]) -> Vec<turso::Value> {
    params.iter().copied().map(Into::into).collect()
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) async fn execute(runner: &impl Runner, query: &SQL<'_, SQLiteValue<'_>>) -> Result<u64> {
    let executor = runner.executor()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    executor
        .exec(&sql, driver_values(&params))
        .await
        .with_query(|| QueryContext::new(&sql, &params))
}

/// Runs a query and decodes every row.
pub(crate) async fn all<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    mut decode: impl FnMut(&Row) -> Result<R>,
) -> Result<Vec<R>> {
    let executor = runner.executor()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut rows = executor
        .fetch(&sql, driver_values(&params))
        .await
        .with_query(context)?;
    let mut decoded = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(DrizzleError::from)
        .with_query(context)?
    {
        decoded.push(decode(&row)?);
    }
    Ok(decoded)
}

/// Runs a query and hands out its rows, each fetched when it is read.
pub(crate) async fn rows<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: fn(&Row) -> Result<R>,
) -> Result<Rows<R>> {
    let executor = runner.executor()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    let rows = executor
        .fetch(&sql, driver_values(&params))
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
    let executor = runner.executor()?;
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    let first = async {
        let mut rows = executor.fetch(&sql, driver_values(&params)).await?;
        let first = rows.next().await?;
        // Turso owns the live statement through `Rows`. Step it to the end, so
        // that reading one row (of a `RETURNING` query, say) does not keep a
        // read or write transaction open until the cursor is dropped.
        while rows.next().await?.is_some() {}
        Ok::<_, DrizzleError>(first)
    };
    let first = first
        .await
        .with_query(|| QueryContext::new(&sql, &params))?;
    first.map(|row| decode(&row)).transpose()
}
