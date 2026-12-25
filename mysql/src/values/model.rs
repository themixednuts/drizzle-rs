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

impl<'a, T> From<T> for MySQLInsertValue<'a, MySQLValue<'a>, T>
where
    T: Into<MySQLValue<'a>>,
{
    fn from(value: T) -> Self {
        Self::Value(ColumnValue::param(value.into()))
    }
}

impl<'a, T, Target, TargetNull> From<T>
    for MySQLUpdateValue<'a, MySQLValue<'a>, T, Target, TargetNull>
where
    T: Into<MySQLValue<'a>>,
    Target: DataType,
    TargetNull: Nullability,
{
    fn from(value: T) -> Self {
        Self::Value(ColumnValue::param(value.into()))
    }
}

impl<'a> From<&'a str> for MySQLInsertValue<'a, MySQLValue<'a>, String> {
    fn from(value: &'a str) -> Self {
        Self::Value(ColumnValue::param(value.into()))
    }
}

impl<'a, Target, TargetNull> From<&'a str>
    for MySQLUpdateValue<'a, MySQLValue<'a>, String, Target, TargetNull>
where
    Target: DataType,
    TargetNull: Nullability,
{
    fn from(value: &'a str) -> Self {
        Self::Value(ColumnValue::param(value.into()))
    }
}
