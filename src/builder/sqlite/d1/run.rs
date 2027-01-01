//! Runs statements on a database handle.

use alloc::sync::Arc;

use ::worker::wasm_bindgen_futures::JsFuture;
use ::worker::{D1Database, D1PreparedStatement, D1Result, SqlStorageValue};
use drizzle_core::{
    SQL,
    dialect::ParamStyle,
    error::{DrizzleError, QueryContext, Result, ResultExt},
};
use drizzle_sqlite::{row::SQLiteRow, values::SQLiteValue};
use js_sys::{Array, Promise, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, prelude::wasm_bindgen};

use super::Drizzle;
use crate::builder::sqlite::{
    js::{bind_values, js_error, js_message, owned_value},
    rows::Rows,
};

/// How statements write placeholders: D1 has no named parameters.
pub(crate) const PARAM_STYLE: ParamStyle = ParamStyle::Question;

#[wasm_bindgen]
extern "C" {
    /// A `D1PreparedStatement`, seen through the option `worker` doesn't bind.
    type RawStatement;

    /// Runs the statement and resolves to its rows as arrays, the column names
    /// first when `options.columnNames` is set.
    #[wasm_bindgen(method, catch)]
    fn raw(this: &RawStatement, options: &JsValue) -> core::result::Result<Promise, JsValue>;
}

fn thrown(error: &JsValue) -> DrizzleError {
    DrizzleError::Other(js_message(error).into())
}

pub(crate) fn d1_error(error: ::worker::Error) -> DrizzleError {
    match error {
        // `worker` displays these as a JavaScript stack trace.
        ::worker::Error::D1(error) => thrown(error.as_ref()),
        error => js_error(error),
    }
}

pub(crate) fn prepare(
    conn: &D1Database,
    sql: &str,
    params: &[&SQLiteValue<'_>],
) -> Result<D1PreparedStatement> {
    drizzle_core::drizzle_trace_query!(sql, params.len());
    let values: Vec<JsValue> = bind_values(params)?.into_iter().map(Into::into).collect();
    conn.prepare(sql).bind(&values).map_err(d1_error)
}

/// `result`, or D1's own message when it reports a failure.
pub(crate) fn succeeded(result: D1Result) -> Result<D1Result> {
    if result.success() {
        return Ok(result);
    }
    let message = result.error().unwrap_or_else(|| "D1 query failed".into());
    Err(DrizzleError::Other(message.into()))
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) async fn run(conn: &D1Database, sql: &str, params: &[&SQLiteValue<'_>]) -> Result<u64> {
    let run = async {
        let result = prepare(conn, sql, params)?.run().await.map_err(d1_error)?;
        let meta = succeeded(result)?.meta().map_err(d1_error)?;
        Ok::<_, DrizzleError>(meta.and_then(|meta| meta.changes).unwrap_or(0) as u64)
    };
    run.await.with_query(|| QueryContext::new(sql, params))
}

/// Runs a query and returns its rows.
pub(crate) async fn fetch(
    conn: &D1Database,
    sql: &str,
    params: &[&SQLiteValue<'_>],
) -> Result<Vec<SQLiteRow>> {
    let fetch = async {
        let options = js_sys::Object::new();
        js_sys::Reflect::set(&options, &"columnNames".into(), &JsValue::TRUE)
            .map_err(|error| thrown(&error))?;
        let statement = prepare(conn, sql, params)?;
        let statement: &JsValue = statement.inner().as_ref();
        let rows = statement
            .unchecked_ref::<RawStatement>()
            .raw(&options)
            .map_err(|error| thrown(&error))?;
        let rows = JsFuture::from(rows).await.map_err(|error| thrown(&error))?;

        let mut rows = Array::from(&rows).into_iter();
        let columns: Arc<[String]> = rows
            .next()
            .map(|names| Array::from(&names))
            .into_iter()
            .flatten()
            .map(|name| name.as_string().unwrap_or_default())
            .collect();
        rows.map(|row| {
            let values = Array::from(&row).into_iter().map(row_value);
            Ok(SQLiteRow::new(
                columns.clone(),
                values.collect::<Result<_>>()?,
            ))
        })
        .collect::<Result<Vec<_>>>()
    };
    fetch.await.with_query(|| QueryContext::new(sql, params))
}

/// Converts one value of a row. D1 returns a BLOB as an array of its bytes.
fn row_value(value: JsValue) -> Result<SQLiteValue<'static>> {
    if Array::is_array(&value) {
        let bytes = Uint8Array::new(&value).to_vec();
        return Ok(SQLiteValue::Blob(bytes.into()));
    }
    SqlStorageValue::try_from(value)
        .map(owned_value)
        .map_err(d1_error)
}

/// Runs a statement and returns the number of rows it changed.
pub(crate) async fn execute<Schema>(
    runner: &Drizzle<Schema>,
    query: &SQL<'_, SQLiteValue<'_>>,
) -> Result<u64> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    run(&runner.conn, &sql, &params).await
}

/// Runs a query and decodes every row.
pub(crate) async fn all<Schema, R>(
    runner: &Drizzle<Schema>,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnMut(&SQLiteRow) -> Result<R>,
) -> Result<Vec<R>> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    fetch(&runner.conn, &sql, &params)
        .await?
        .iter()
        .map(decode)
        .collect()
}

/// Runs a query and hands out its decoded rows.
pub(crate) async fn rows<Schema, R>(
    runner: &Drizzle<Schema>,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnMut(&SQLiteRow) -> Result<R>,
) -> Result<Rows<R>> {
    all(runner, query, decode).await.map(Rows::new)
}

/// Runs a query and decodes its first row.
pub(crate) async fn get<Schema, R>(
    runner: &Drizzle<Schema>,
    query: &SQL<'_, SQLiteValue<'_>>,
    decode: impl FnOnce(&SQLiteRow) -> Result<R>,
) -> Result<Option<R>> {
    let (sql, params) = query.build_with(PARAM_STYLE);
    let rows = fetch(&runner.conn, &sql, &params).await?;
    rows.first().map(decode).transpose()
}
