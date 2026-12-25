//! What the fields of the generated insert and update models hold.

use super::PostgresValue;
use crate::prelude::*;
use drizzle_core::expr::Nullability;
use drizzle_core::model::ColumnValue;
use drizzle_core::types::DataType;

#[cfg(feature = "uuid")]
use uuid::Uuid;

drizzle_core::model_values!(
    PostgresInsertValue,
    PostgresUpdateValue,
    PostgresValue,
    PostgresDialect,
    crate::types::Any
);

fn bind<'a, T, Column>(value: T) -> ColumnValue<'a, PostgresValue<'a>, Column>
where
    T: TryInto<PostgresValue<'a>>,
{
    // A failed conversion is a caller bug; storing NULL in its place would
    // lose the value silently.
    ColumnValue::param(value.try_into().unwrap_or_else(|_| {
        panic!(
            "could not convert a `{}` to a PostgreSQL value",
            core::any::type_name::<T>()
        )
    }))
}

/// Converts any value that converts to a [`PostgresValue`] (enums,
/// `ArrayString`, `ArrayVec`, ...).
///
/// # Panics
///
/// Panics when the value fails to convert (a JSON payload that fails to
/// serialize, for example), rather than storing NULL in its place.
impl<'a, T> From<T> for PostgresInsertValue<'a, PostgresValue<'a>, T>
where
    T: TryInto<PostgresValue<'a>>,
{
    fn from(value: T) -> Self {
        Self::Value(bind(value))
    }
}

/// Converts any value that converts to a [`PostgresValue`].
///
/// # Panics
///
/// Panics when the value fails to convert (a JSON payload that fails to
/// serialize, for example), rather than storing NULL in its place.
impl<'a, T, Target, TargetNull> From<T>
    for PostgresUpdateValue<'a, PostgresValue<'a>, T, Target, TargetNull>
where
    T: TryInto<PostgresValue<'a>>,
    Target: DataType,
    TargetNull: Nullability,
{
    fn from(value: T) -> Self {
        Self::Value(bind(value))
    }
}

/// Arguments of a `String` column other than a `String`.
macro_rules! string_column {
    ($($(#[$attr:meta])* $from:ty, |$value:ident| $convert:expr;)*) => {$(
        $(#[$attr])*
        impl<'a> From<$from> for PostgresInsertValue<'a, PostgresValue<'a>, String> {
            fn from($value: $from) -> Self {
                Self::Value(bind($convert))
            }
        }

        $(#[$attr])*
        impl<'a, Target, TargetNull> From<$from>
            for PostgresUpdateValue<'a, PostgresValue<'a>, String, Target, TargetNull>
        where
            Target: DataType,
            TargetNull: Nullability,
        {
            fn from($value: $from) -> Self {
                Self::Value(bind($convert))
            }
        }
    )*};
}

string_column! {
    &'a str, |value| value;
    #[cfg(feature = "uuid")]
    Uuid, |value| PostgresValue::Uuid(value);
    #[cfg(feature = "uuid")]
    &'a Uuid, |value| PostgresValue::Uuid(*value);
}
