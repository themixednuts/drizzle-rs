//! `SQLiteValueRow` adapter for [`turso::Row`].
//!
//! All leaf `FromDrizzleRow` impls live in [`super::sqlite_value`] keyed on
//! the [`super::sqlite_value::SQLiteValueRow`] trait. This file is just the
//! one-screen normalizer that converts a `turso::Value` into a
//! [`super::sqlite_value::SQLiteCell`].

use crate::error::DrizzleError;
use crate::row::sqlite_value::{SQLiteCell, SQLiteValueRow};

impl SQLiteValueRow for ::turso::Row {
    fn cell_at(&self, offset: usize) -> Result<SQLiteCell, DrizzleError> {
        let val = self
            .get_value(offset)
            .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))?;
        if val.is_null() {
            return Ok(SQLiteCell::Null);
        }
        if let Some(i) = val.as_integer() {
            return Ok(SQLiteCell::Integer(*i));
        }
        if let Some(r) = val.as_real() {
            return Ok(SQLiteCell::Real(*r));
        }
        if let Some(s) = val.as_text() {
            return Ok(SQLiteCell::Text(s.to_string()));
        }
        if let Some(b) = val.as_blob() {
            return Ok(SQLiteCell::Blob(b.to_vec()));
        }
        Err(DrizzleError::ConversionError(
            "turso::Value variant outside SQLite storage classes".into(),
        ))
    }
}
