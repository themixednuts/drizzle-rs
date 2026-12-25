//! What the fields of the generated insert and update models hold.

use super::MySQLValue;
use crate::prelude::*;
use drizzle_core::expr::Nullability;
use drizzle_core::model::ColumnValue;
use drizzle_core::types::DataType;

drizzle_core::model_values!(
    MySQLInsertValue,
    MySQLUpdateValue,
    MySQLValue,
    MySQLDialect,
    crate::types::Any
);

macro_rules! from_rust_values {
    ($($Model:ident)*) => {$(
        impl<'a, T, Target, TargetNull> From<T>
            for $Model<'a, MySQLValue<'a>, T, Target, TargetNull>
        where
            T: Into<MySQLValue<'a>>,
            Target: DataType,
            TargetNull: Nullability,
        {
            fn from(value: T) -> Self {
                Self::Value(ColumnValue::param(value.into()))
            }
        }

        impl<'a, Target, TargetNull> From<&'a str>
            for $Model<'a, MySQLValue<'a>, String, Target, TargetNull>
        where
            Target: DataType,
            TargetNull: Nullability,
        {
            fn from(value: &'a str) -> Self {
                Self::Value(ColumnValue::param(value.into()))
            }
        }
    )*};
}

from_rust_values!(MySQLInsertValue MySQLUpdateValue);
