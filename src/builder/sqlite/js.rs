//! SQLite values as the Cloudflare runtime passes them, shared by the D1 and
//! Durable Objects drivers.

use ::worker::SqlStorageValue;
use drizzle_core::error::{DrizzleError, Result};
use drizzle_core::row::DecodeSelectedRef;
use drizzle_sqlite::row::SQLiteRow;
use drizzle_sqlite::values::{OwnedSQLiteValue, SQLiteValue};
use wasm_bindgen::{JsCast, JsValue};

/// Converts a query's parameters.
///
/// The runtime takes integers as JavaScript numbers, which hold every integer
/// only up to 2^53. A larger one is an error, so that it is never stored
/// rounded.
pub(crate) fn bind_values(params: &[&SQLiteValue<'_>]) -> Result<Vec<SqlStorageValue>> {
    params.iter().map(|value| bind_value(value)).collect()
}

fn bind_value(value: &SQLiteValue<'_>) -> Result<SqlStorageValue> {
    Ok(match value {
        SQLiteValue::Null => SqlStorageValue::Null,
        SQLiteValue::Integer(value) => SqlStorageValue::try_from_i64(*value).map_err(|_| {
            DrizzleError::ParameterError(
                format!(
                    "cannot bind {value}: the Cloudflare runtime passes integers as JavaScript \
                     numbers, which are exact only up to 2^53. Store larger ones as TEXT"
                )
                .into(),
            )
        })?,
        SQLiteValue::Real(value) => SqlStorageValue::Float(*value),
        SQLiteValue::Text(value) => SqlStorageValue::String(value.as_ref().to_owned()),
        SQLiteValue::Blob(value) => SqlStorageValue::Blob(value.as_ref().to_vec()),
    })
}

/// Converts a value read from a row. A number above 2^53 becomes a REAL, which
/// integer types refuse to decode.
pub(crate) fn owned_value(value: SqlStorageValue) -> OwnedSQLiteValue {
    match value {
        SqlStorageValue::Null => OwnedSQLiteValue::Null,
        SqlStorageValue::Boolean(value) => OwnedSQLiteValue::Integer(value.into()),
        SqlStorageValue::Integer(value) => OwnedSQLiteValue::Integer(value),
        SqlStorageValue::Float(value) => OwnedSQLiteValue::Real(value),
        SqlStorageValue::String(value) => OwnedSQLiteValue::Text(value),
        SqlStorageValue::Blob(value) => OwnedSQLiteValue::Blob(value.into()),
    }
}

/// Decodes a query's rows into `R`, as its select marker `Mk` does.
pub(crate) fn decode_selected<Mk, R>(rows: &[SQLiteRow]) -> Result<Vec<R>>
where
    for<'r> Mk: DecodeSelectedRef<&'r SQLiteRow, R>,
{
    rows.iter().map(Mk::decode).collect()
}

/// The message of a value thrown by JavaScript.
pub(crate) fn js_message(value: &JsValue) -> String {
    match value.dyn_ref::<js_sys::Error>() {
        Some(error) => error.message().into(),
        None => value.as_string().unwrap_or_else(|| format!("{value:?}")),
    }
}

pub(crate) fn js_error(error: impl core::fmt::Display) -> DrizzleError {
    DrizzleError::Other(error.to_string().into())
}
