//! What the fields of the generated insert and update models hold.

use super::SQLiteValue;
use crate::prelude::*;
use drizzle_core::expr::Nullability;
use drizzle_core::model::ColumnValue;
use drizzle_core::types::DataType;

drizzle_core::model_values!(
    SQLiteInsertValue,
    SQLiteUpdateValue,
    SQLiteValue,
    SQLiteDialect,
    crate::types::Any
);

/// Converts `value` to the column's type `U`, then to a bound value.
fn bind<'a, T, U, Column>(value: T) -> ColumnValue<'a, SQLiteValue<'a>, Column>
where
    T: TryInto<U>,
    U: TryInto<SQLiteValue<'a>>,
{
    // A value that does not fit the column type is a caller bug; storing NULL
    // in its place would lose it silently.
    let value: U = value.try_into().unwrap_or_else(|_| {
        panic!(
            "a `{}` does not fit a `{}` column",
            core::any::type_name::<T>(),
            core::any::type_name::<U>()
        )
    });
    ColumnValue::param(value.try_into().unwrap_or_else(|_| {
        panic!(
            "could not convert a `{}` to a SQLite value",
            core::any::type_name::<U>()
        )
    }))
}

/// Converts an argument to the column's type, then to a bound value.
///
/// # Panics
///
/// Panics when the argument does not fit the column type (an integer out of
/// range, a JSON payload that fails to serialize), rather than storing NULL in
/// its place.
impl<'a, T, U> From<T> for SQLiteInsertValue<'a, SQLiteValue<'a>, U>
where
    T: TryInto<SQLiteValue<'a>> + TryInto<U>,
    U: TryInto<SQLiteValue<'a>>,
{
    fn from(value: T) -> Self {
        Self::Value(bind::<T, U, _>(value))
    }
}

/// Converts an argument to the column's type, then to a bound value.
///
/// # Panics
///
/// Panics when the argument does not fit the column type (an integer out of
/// range, a JSON payload that fails to serialize), rather than storing NULL in
/// its place.
impl<'a, T, U, Target, TargetNull> From<T>
    for SQLiteUpdateValue<'a, SQLiteValue<'a>, U, Target, TargetNull>
where
    T: TryInto<SQLiteValue<'a>> + TryInto<U>,
    U: TryInto<SQLiteValue<'a>>,
    Target: DataType,
    TargetNull: Nullability,
{
    fn from(value: T) -> Self {
        Self::Value(bind::<T, U, _>(value))
    }
}

impl<'a, const N: usize> From<[u8; N]> for SQLiteInsertValue<'a, SQLiteValue<'a>, Vec<u8>> {
    fn from(value: [u8; N]) -> Self {
        Self::Value(ColumnValue::param(SQLiteValue::Blob(Cow::Owned(
            value.to_vec(),
        ))))
    }
}

impl<'a, const N: usize, Target, TargetNull> From<[u8; N]>
    for SQLiteUpdateValue<'a, SQLiteValue<'a>, Vec<u8>, Target, TargetNull>
where
    Target: DataType,
    TargetNull: Nullability,
{
    fn from(value: [u8; N]) -> Self {
        Self::Value(ColumnValue::param(SQLiteValue::Blob(Cow::Owned(
            value.to_vec(),
        ))))
    }
}
