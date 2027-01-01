//! Runs statements on a database handle or a transaction.

use alloc::sync::Arc;

use ::worker::{SqlCursor, SqlStorage};
use drizzle_core::{
    SQL,
    dialect::ParamStyle,
    error::{DrizzleError, QueryContext, Result, ResultExt},
};
use drizzle_sqlite::{row::SQLiteRow, values::SQLiteValue};

use super::Drizzle;
use crate::builder::sqlite::{
    js::{bind_values, js_error, owned_value},
    rows::Rows,
};

/// How statements write placeholders: the storage takes values by position only.
pub(crate) const PARAM_STYLE: ParamStyle = ParamStyle::Question;

pub(crate) trait Runner {
    fn storage(&self) -> &SqlStorage;
}

impl<Schema> Runner for Drizzle<Schema> {
    fn storage(&self) -> &SqlStorage {
        self.conn.sql()
    }
}

fn exec(conn: &SqlStorage, sql: &str, params: &[&SQLiteValue<'_>]) -> Result<SqlCursor> {
    drizzle_core::drizzle_trace_query!(sql, params.len());
    conn.exec(sql, Some(bind_values(params)?)).map_err(js_error)
}

/// Runs a statement and returns the number of rows it wrote.
pub(crate) fn run(conn: &SqlStorage, sql: &str, params: &[&SQLiteValue<'_>]) -> Result<u64> {
    let run = || {
        let cursor = exec(conn, sql, params)?;
        // The count is complete once every row has been read.
        for row in cursor.raw() {
            row.map_err(js_error)?;
        }
        Ok::<_, DrizzleError>(cursor.rows_written() as u64)
    };
    run().with_query(|| QueryContext::new(sql, params))
}

/// Runs a query and returns its rows.
pub(crate) fn fetch(
    conn: &SqlStorage,
    sql: &str,
    params: &[&SQLiteValue<'_>],
) -> Result<Vec<SQLiteRow>> {
    let fetch = || {
        let cursor = exec(conn, sql, params)?;
        let columns: Arc<[String]> = cursor.column_names().into();
        cursor
            .raw()
            .map(|row| {
                let values = row.map_err(js_error)?.into_iter().map(owned_value);
                Ok(SQLiteRow::new(columns.clone(), values.collect()))
            })
            .collect::<Result<Vec<_>>>()
    };
    fetch().with_query(|| QueryContext::new(sql, params))
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) fn execute(runner: &impl Runner, query: &SQL<'_, SQLiteValue<'_>>) -> Result<u64> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    run(runner.storage(), &sql, &params)
}

/// Runs a query and decodes every row.
pub(crate) fn all<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnMut(&SQLiteRow) -> Result<R>,
) -> Result<Vec<R>> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    fetch(runner.storage(), &sql, &params)?
        .iter()
        .map(decode)
        .collect()
}

/// Runs a query and hands out its decoded rows.
pub(crate) fn rows<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnMut(&SQLiteRow) -> Result<R>,
) -> Result<Rows<R>> {
    all(runner, query, decode).map(Rows::new)
}

/// Runs a query and decodes its first row.
pub(crate) fn get<R>(
    runner: &impl Runner,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnOnce(&SQLiteRow) -> Result<R>,
) -> Result<Option<R>> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    let rows = fetch(runner.storage(), &sql, &params)?;
    rows.first().map(decode).transpose()
}
