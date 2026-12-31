//! `SQLiteValueRow` adapter for [`rusqlite::Row`].
//!
//! It turns a `rusqlite::types::ValueRef` into a [`SQLiteCell`]. The
//! `FromDrizzleRow` impls are in [`super::sqlite_value`].

use crate::error::DrizzleError;
use crate::row::sqlite_value::{SQLiteCell, SQLiteValueRow};

impl SQLiteValueRow for ::rusqlite::Row<'_> {
    fn cell_at(&self, offset: usize) -> Result<SQLiteCell, DrizzleError> {
        let value = self
            .get_ref(offset)
            .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))?;
        Ok(match value {
            ::rusqlite::types::ValueRef::Null => SQLiteCell::Null,
            ::rusqlite::types::ValueRef::Integer(i) => SQLiteCell::Integer(i),
            ::rusqlite::types::ValueRef::Real(r) => SQLiteCell::Real(r),
            ::rusqlite::types::ValueRef::Text(bytes) => {
                let s = core::str::from_utf8(bytes)
                    .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))?
                    .to_owned();
                SQLiteCell::Text(s)
            }
            ::rusqlite::types::ValueRef::Blob(bytes) => SQLiteCell::Blob(bytes.to_vec()),
        })
    }

    /// Looks at the cell's type without copying its text or blob.
    #[inline]
    fn is_null_at(&self, offset: usize) -> Result<bool, DrizzleError> {
        let value = self
            .get_ref(offset)
            .map_err(|e| DrizzleError::ConversionError(e.to_string().into()))?;
        Ok(matches!(value, ::rusqlite::types::ValueRef::Null))
    }
}
