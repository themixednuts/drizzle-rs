//! Rows held in memory.

use crate::prelude::*;
use crate::traits::{DrizzleRowByIndex, DrizzleRowByName, FromSQLiteValue};
use crate::values::{OwnedSQLiteValue, SQLiteValueRef};
use drizzle_core::error::DrizzleError;
use drizzle_core::row::{SQLiteCell, SQLiteValueRow};

/// A SQLite row held in memory, its columns in SELECT order.
///
/// PRAGMAs return their undecoded rows as this type, and the Cloudflare
/// drivers (D1 and Durable Objects) decode every query through it.
///
/// ```
/// use drizzle_sqlite::row::SQLiteRow;
/// use drizzle_sqlite::values::OwnedSQLiteValue;
///
/// let row = SQLiteRow::from(vec![
///     OwnedSQLiteValue::Integer(1),
///     OwnedSQLiteValue::Text("Ada".into()),
/// ]);
///
/// assert_eq!(row.get::<i32>(0)?, 1);
/// assert_eq!(row.get::<String>(1)?, "Ada");
/// assert!(row.get::<String>(2).is_err());
/// # Ok::<(), drizzle_core::error::DrizzleError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct SQLiteRow {
    columns: Arc<[String]>,
    values: Vec<OwnedSQLiteValue>,
}

impl SQLiteRow {
    /// Makes a row from its `values` and the names of its `columns`, which the
    /// rows of one query share.
    #[must_use]
    pub const fn new(columns: Arc<[String]>, values: Vec<OwnedSQLiteValue>) -> Self {
        Self { columns, values }
    }

    /// The names of the row's columns, in order.
    ///
    /// Empty when the names are not known, as in a row made from a
    /// `turso::Row`.
    #[must_use]
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// The row's values, in column order.
    #[must_use]
    pub fn values(&self) -> &[OwnedSQLiteValue] {
        &self.values
    }

    /// Decodes the column at `index`, counting from zero.
    ///
    /// # Errors
    ///
    /// Returns an error when the row has no such column or its value does not
    /// fit `T`.
    pub fn get<T: FromSQLiteValue>(&self, index: usize) -> Result<T, DrizzleError> {
        T::from_sqlite_ref(match self.value(index)? {
            OwnedSQLiteValue::Integer(value) => SQLiteValueRef::Integer(*value),
            OwnedSQLiteValue::Real(value) => SQLiteValueRef::Real(*value),
            OwnedSQLiteValue::Text(value) => SQLiteValueRef::Text(value),
            OwnedSQLiteValue::Blob(value) => SQLiteValueRef::Blob(value),
            OwnedSQLiteValue::Null => SQLiteValueRef::Null,
        })
    }

    fn value(&self, index: usize) -> Result<&OwnedSQLiteValue, DrizzleError> {
        self.values.get(index).ok_or_else(|| {
            DrizzleError::ConversionError(
                format!("no column {index} in a row of {}", self.values.len()).into(),
            )
        })
    }
}

/// A row whose column names are not known.
impl From<Vec<OwnedSQLiteValue>> for SQLiteRow {
    fn from(values: Vec<OwnedSQLiteValue>) -> Self {
        Self::new(Arc::default(), values)
    }
}

/// Lets a raw query on D1 or Durable Objects return its rows undecoded.
impl TryFrom<&Self> for SQLiteRow {
    type Error = DrizzleError;

    fn try_from(row: &Self) -> Result<Self, DrizzleError> {
        Ok(row.clone())
    }
}

impl DrizzleRowByIndex for SQLiteRow {
    fn get_column<T: FromSQLiteValue>(&self, idx: usize) -> Result<T, DrizzleError> {
        self.get(idx)
    }
}

impl DrizzleRowByName for SQLiteRow {
    fn get_column_by_name<T: FromSQLiteValue>(&self, name: &str) -> Result<T, DrizzleError> {
        let index = self
            .columns
            .iter()
            .position(|column| column == name)
            .ok_or_else(|| {
                DrizzleError::ConversionError(format!("column '{name}' not found").into())
            })?;
        self.get(index)
    }
}

impl SQLiteValueRow for SQLiteRow {
    fn cell_at(&self, offset: usize) -> Result<SQLiteCell, DrizzleError> {
        Ok(match self.value(offset)?.clone() {
            OwnedSQLiteValue::Integer(value) => SQLiteCell::Integer(value),
            OwnedSQLiteValue::Real(value) => SQLiteCell::Real(value),
            OwnedSQLiteValue::Text(value) => SQLiteCell::Text(value),
            OwnedSQLiteValue::Blob(value) => SQLiteCell::Blob(value.into()),
            OwnedSQLiteValue::Null => SQLiteCell::Null,
        })
    }

    fn is_null_at(&self, offset: usize) -> Result<bool, DrizzleError> {
        Ok(matches!(self.value(offset)?, OwnedSQLiteValue::Null))
    }
}

#[cfg(feature = "rusqlite")]
impl TryFrom<&rusqlite::Row<'_>> for SQLiteRow {
    type Error = DrizzleError;

    fn try_from(row: &rusqlite::Row<'_>) -> Result<Self, DrizzleError> {
        let names = row.as_ref().column_names();
        let values = (0..names.len())
            .map(|index| Ok(row.get_ref(index)?.into()))
            .collect::<Result<_, DrizzleError>>()?;
        Ok(Self::new(
            names.into_iter().map(String::from).collect(),
            values,
        ))
    }
}

/// libsql and turso have the same row API and the same `Value` variants.
#[cfg(any(feature = "libsql", feature = "turso"))]
macro_rules! row_values {
    ($driver:ident, $row:expr) => {
        (0..$row.column_count())
            .map(|index| {
                Ok(match $row.get_value(index)? {
                    $driver::Value::Integer(value) => OwnedSQLiteValue::Integer(value),
                    $driver::Value::Real(value) => OwnedSQLiteValue::Real(value),
                    $driver::Value::Text(value) => OwnedSQLiteValue::Text(value),
                    $driver::Value::Blob(value) => OwnedSQLiteValue::Blob(value.into()),
                    $driver::Value::Null => OwnedSQLiteValue::Null,
                })
            })
            .collect::<Result<Vec<_>, DrizzleError>>()
    };
}

#[cfg(feature = "libsql")]
impl TryFrom<&libsql::Row> for SQLiteRow {
    type Error = DrizzleError;

    fn try_from(row: &libsql::Row) -> Result<Self, DrizzleError> {
        let names = (0..row.column_count())
            .map(|index| row.column_name(index).unwrap_or_default().to_owned())
            .collect();
        Ok(Self::new(names, row_values!(libsql, row)?))
    }
}

#[cfg(feature = "turso")]
impl TryFrom<&turso::Row> for SQLiteRow {
    type Error = DrizzleError;

    fn try_from(row: &turso::Row) -> Result<Self, DrizzleError> {
        row_values!(turso, row).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_core::row::FromDrizzleRow;

    fn row() -> SQLiteRow {
        SQLiteRow::from(vec![
            OwnedSQLiteValue::Integer(1),
            OwnedSQLiteValue::Text("Ada".into()),
            OwnedSQLiteValue::Null,
            OwnedSQLiteValue::Blob(vec![1, 2].into()),
            OwnedSQLiteValue::Real(1e17),
        ])
    }

    #[test]
    fn decodes_by_position() {
        let row = row();
        assert!(row.get::<bool>(0).unwrap());
        assert_eq!(row.get::<Option<i64>>(2).unwrap(), None);
        assert_eq!(row.get::<Vec<u8>>(3).unwrap(), [1, 2]);
        assert!(row.get::<i64>(2).is_err());
        assert!(row.get::<i64>(5).is_err());

        let (id, name): (i64, String) = FromDrizzleRow::from_row_at(&row, 0).unwrap();
        assert_eq!((id, name.as_str()), (1, "Ada"));
        assert_eq!(<Option<String>>::from_row_at(&row, 2).unwrap(), None);
        assert!(<Option<String>>::from_row_at(&row, 5).is_err());
    }

    #[test]
    fn decodes_by_name() {
        let columns = Arc::from(["id".to_string(), "name".to_string()]);
        let row = SQLiteRow::new(
            columns,
            vec![
                OwnedSQLiteValue::Integer(1),
                OwnedSQLiteValue::Text("Ada".into()),
            ],
        );
        assert_eq!(row.get_column_by_name::<String>("name").unwrap(), "Ada");
        assert!(row.get_column_by_name::<String>("email").is_err());
    }

    /// JavaScript numbers above 2^53 may stand for another integer.
    #[test]
    fn inexact_integers_are_errors() {
        let row = row();
        assert!(row.get::<i64>(4).is_err());
        assert!(<i64 as FromDrizzleRow<_>>::from_row_at(&row, 4).is_err());
        assert_eq!(row.get::<f64>(4).unwrap(), 1e17);
    }
}
