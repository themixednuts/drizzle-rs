//! Runs statements on a database handle or a transaction.

use drizzle_core::{
    SQL,
    error::{QueryContext, Result, ResultExt},
};
use drizzle_sqlite::values::SQLiteValue;
use rusqlite::{Connection, OptionalExtension as _, Row, params_from_iter};

use super::Drizzle;
use crate::builder::sqlite::{common::is_pragma, rows::Rows};

pub(crate) trait Runner {
    fn conn(&self) -> &Connection;
}

impl<Schema> Runner for Drizzle<Schema> {
    fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// Runs a prepared statement and returns the number of rows it changed.
///
/// A statement with a `RETURNING` clause returns rows, which rusqlite's
/// `execute` rejects after SQLite has already applied the change. It is
/// stepped to completion instead; the rows it returned are the rows it
/// changed.
pub(crate) fn run_statement<P: rusqlite::Params>(
    statement: &mut rusqlite::Statement<'_>,
    params: P,
) -> rusqlite::Result<u64> {
    if statement.column_count() == 0 {
        // A row count fits in u64 on every target.
        return statement.execute(params).map(|changed| changed as u64);
    }
    let mut rows = statement.query(params)?;
    let mut changed = 0;
    while rows.next()?.is_some() {
        changed += 1;
    }
    Ok(changed)
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) fn execute(runner: &impl Runner, query: &SQL<'_, SQLiteValue<'_>>) -> Result<u64> {
    #[cfg(feature = "profiling")]
    drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "execute");
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());

    let conn = runner.conn();
    let values = params_from_iter(params.iter().copied());
    let changed = if query.has_returning() || is_pragma(&sql) {
        conn.prepare(&sql)
            .and_then(|mut statement| run_statement(&mut statement, values))
    } else {
        // Unlike a prepared statement, this rejects trailing statements. A row
        // count fits in u64 on every target.
        conn.execute(&sql, values).map(|changed| changed as u64)
    };
    changed.with_query(|| QueryContext::new(&sql, &params))
}

/// Runs a query and decodes every row.
pub(crate) fn all<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    mut decode: impl for<'r> FnMut(&'r Row<'r>) -> Result<R>,
) -> Result<Vec<R>> {
    #[cfg(feature = "profiling")]
    drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "all");
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut statement = runner.conn().prepare(&sql).with_query(context)?;
    let mut rows = statement
        .query(params_from_iter(params.iter().copied()))
        .with_query(context)?;
    let mut decoded = Vec::new();
    while let Some(row) = rows.next().with_query(context)? {
        decoded.push(decode(row)?);
    }
    Ok(decoded)
}

/// Runs a query and hands out its decoded rows.
pub(crate) fn rows<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl for<'r> FnMut(&'r Row<'r>) -> Result<R>,
) -> Result<Rows<R>> {
    all(runner, query, decode).map(Rows::new)
}

/// Runs a query and decodes its first row.
pub(crate) fn get<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl for<'r> FnOnce(&'r Row<'r>) -> Result<R>,
) -> Result<Option<R>> {
    #[cfg(feature = "profiling")]
    drizzle_core::drizzle_profile_scope!("sqlite.rusqlite", "get");
    let (sql, params) = query.build();
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    let context = || QueryContext::new(&sql, &params);

    let mut statement = runner.conn().prepare(&sql).with_query(context)?;
    statement
        .query_row(params_from_iter(params.iter().copied()), |row| {
            Ok(decode(row))
        })
        .optional()
        .with_query(context)?
        .transpose()
}
