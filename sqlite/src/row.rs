//! Rows held in memory.

use crate::prelude::*;
use crate::traits::{DrizzleRowByIndex, DrizzleRowByName, FromSQLiteValue};
use crate::values::SQLiteValue;
use drizzle_core::error::DrizzleError;
use drizzle_core::row::{FromDrizzleRow, SQLiteCell, SQLiteValueRow};

/// A SQLite row held in memory, its columns in SELECT order.
///
/// PRAGMAs return their undecoded rows as this type, a raw query can, and the
/// Cloudflare drivers (D1 and Durable Objects) decode every query through it.
///
/// ```
/// use drizzle_sqlite::row::SQLiteRow;
/// use drizzle_sqlite::values::SQLiteValue;
///
/// let row = SQLiteRow::from(vec![
///     SQLiteValue::Integer(1),
///     SQLiteValue::Text("Ada".into()),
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
    values: Vec<SQLiteValue<'static>>,
}

impl SQLiteRow {
    /// Makes a row from its `values` and the names of its `columns`, which the
    /// rows of one query share.
    #[must_use]
    pub const fn new(columns: Arc<[String]>, values: Vec<SQLiteValue<'static>>) -> Self {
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
    pub fn values(&self) -> &[SQLiteValue<'static>] {
        &self.values
    }

    /// Decodes the column at `index`, counting from zero.
    ///
    /// # Errors
    ///
    /// Returns an error when the row has no such column or its value does not
    /// fit `T`.
    pub fn get<T: FromSQLiteValue>(&self, index: usize) -> Result<T, DrizzleError> {
        self.value(index)?.convert_ref()
    }

    fn value(&self, index: usize) -> Result<&SQLiteValue<'static>, DrizzleError> {
        self.values.get(index).ok_or_else(|| {
            DrizzleError::ConversionError(
                format!("no column {index} in a row of {}", self.values.len()).into(),
            )
        })
    }
}

/// A row whose column names are not known.
impl From<Vec<SQLiteValue<'static>>> for SQLiteRow {
    fn from(values: Vec<SQLiteValue<'static>>) -> Self {
        Self::new(Arc::default(), values)
    }
}

/// Lets a raw query return its rows undecoded.
macro_rules! undecoded {
    ($row:ty) => {
        impl FromDrizzleRow<$row> for SQLiteRow {
            /// The row takes as many columns as there are, so in a tuple it
            /// has to come last.
            const COLUMN_COUNT: usize = 0;

            fn from_row_at(row: &$row, offset: usize) -> Result<Self, DrizzleError> {
                let mut row = Self::try_from(row)?;
                if offset > 0 {
                    row.values.drain(..offset.min(row.values.len()));
                    row.columns = row.columns.iter().skip(offset).cloned().collect();
                }
                Ok(row)
            }
        }
    };
}

undecoded!(SQLiteRow);
#[cfg(feature = "rusqlite")]
undecoded!(rusqlite::Row<'_>);
#[cfg(feature = "libsql")]
undecoded!(libsql::Row);
#[cfg(feature = "turso")]
undecoded!(turso::Row);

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
            SQLiteValue::Integer(value) => SQLiteCell::Integer(value),
            SQLiteValue::Real(value) => SQLiteCell::Real(value),
            SQLiteValue::Text(value) => SQLiteCell::Text(value.into_owned()),
            SQLiteValue::Blob(value) => SQLiteCell::Blob(value.into_owned()),
            SQLiteValue::Null => SQLiteCell::Null,
        })
    }

    fn is_null_at(&self, offset: usize) -> Result<bool, DrizzleError> {
        Ok(matches!(self.value(offset)?, SQLiteValue::Null))
    }
}

#[cfg(feature = "rusqlite")]
impl TryFrom<&rusqlite::Row<'_>> for SQLiteRow {
    type Error = DrizzleError;

    fn try_from(row: &rusqlite::Row<'_>) -> Result<Self, DrizzleError> {
        let names = row.as_ref().column_names();
        let values = (0..names.len())
            .map(|index| Ok(SQLiteValue::from(row.get_ref(index)?).into_owned()))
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
                    $driver::Value::Integer(value) => SQLiteValue::Integer(value),
                    $driver::Value::Real(value) => SQLiteValue::Real(value),
                    $driver::Value::Text(value) => SQLiteValue::Text(value.into()),
                    $driver::Value::Blob(value) => SQLiteValue::Blob(value.into()),
                    $driver::Value::Null => SQLiteValue::Null,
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

    fn row() -> SQLiteRow {
        SQLiteRow::from(vec![
            SQLiteValue::Integer(1),
            SQLiteValue::Text("Ada".into()),
            SQLiteValue::Null,
            SQLiteValue::from(vec![1, 2]),
            SQLiteValue::Real(1e17),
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
    fn decodes_into_the_rest_of_the_row() {
        let (id, rest): (i64, SQLiteRow) = FromDrizzleRow::from_row(&row()).unwrap();
        assert_eq!(id, 1);
        assert_eq!(rest.values().len(), 4);
        assert_eq!(rest.get::<String>(0).unwrap(), "Ada");
    }

    #[test]
    fn decodes_by_name() {
        let columns = Arc::from(["id".to_string(), "name".to_string()]);
        let row = SQLiteRow::new(
            columns,
            vec![SQLiteValue::Integer(1), SQLiteValue::Text("Ada".into())],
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
