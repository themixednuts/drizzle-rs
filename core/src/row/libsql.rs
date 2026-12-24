//! `SQLiteValueRow` adapter for [`libsql::Row`].
//!
//! All leaf `FromDrizzleRow` impls live in [`super::sqlite_value`] keyed on
//! the [`super::sqlite_value::SQLiteValueRow`] trait. This file is just the
//! one-screen normalizer that converts a `libsql::Value` into a
//! [`super::sqlite_value::SQLiteCell`].

use crate::error::DrizzleError;
use crate::row::sqlite_value::{SQLiteCell, SQLiteValueRow};

/// Converts a 0-based column offset into the `i32` index expected by
/// [`libsql::Row::get_value`], erroring if the offset would truncate or wrap.
#[inline]
fn column_index(offset: usize) -> Result<i32, DrizzleError> {
    i32::try_from(offset).map_err(|_| {
        DrizzleError::ConversionError(format!("column offset {offset} does not fit in i32").into())
    })
}

impl SQLiteValueRow for ::libsql::Row {
    fn cell_at(&self, offset: usize) -> Result<SQLiteCell, DrizzleError> {
        let val = self
            .get_value(column_index(offset)?)
            .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))?;
        Ok(match val {
            ::libsql::Value::Null => SQLiteCell::Null,
            ::libsql::Value::Integer(i) => SQLiteCell::Integer(i),
            ::libsql::Value::Real(r) => SQLiteCell::Real(r),
            ::libsql::Value::Text(s) => SQLiteCell::Text(s),
            ::libsql::Value::Blob(b) => SQLiteCell::Blob(b),
        })
    }
}
