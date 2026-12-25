//! What the fields of the generated insert and update models hold.

use crate::param::Param;
use crate::placeholder::Placeholder;
use crate::prelude::*;
use crate::traits::{BorrowedParam, SQLParam};
use crate::{SQL, SQLChunk, Token};
use core::fmt;
use core::marker::PhantomData;

/// A value a model writes to a column of type `T`: a bound value, a
/// placeholder or an SQL expression.
///
/// A parameter is held in place and an expression behind a pointer, so a
/// model with many columns stays small.
#[doc(hidden)]
pub struct ColumnValue<'a, V: SQLParam, T> {
    content: Content<'a, V>,
    column: PhantomData<T>,
}

#[derive(Debug, Clone)]
enum Content<'a, V: SQLParam> {
    Param(Param<'a, V>),
    Expr(Box<SQL<'a, V>>),
}

impl<'a, V: SQLParam, T> ColumnValue<'a, V, T> {
    const fn new(content: Content<'a, V>) -> Self {
        Self {
            content,
            column: PhantomData,
        }
    }

    /// Binds `value` as one parameter.
    pub const fn param(value: V) -> Self {
        Self::new(Content::Param(Param::positional(value)))
    }

    /// Leaves the value for `placeholder` to be bound later.
    pub const fn placeholder(placeholder: Placeholder) -> Self {
        Self::new(Content::Param(Param::new(placeholder, None)))
    }

    /// Writes the expression `sql`.
    pub fn sql(sql: SQL<'a, V>) -> Self {
        Self::new(Content::Expr(Box::new(sql)))
    }

    /// Appends the value to `sql`.
    pub fn write_to(self, sql: &mut SQL<'a, V>) {
        match self.content {
            Content::Param(param) => sql.push_mut(SQLChunk::Param(param)),
            Content::Expr(value) => sql.append_mut(*value),
        }
    }

    /// Appends `"column" = value` to `sql`, the assignments before it.
    pub fn write_assignment(self, column: &'static str, sql: &mut SQL<'a, V>) {
        if !sql.chunks.is_empty() {
            sql.push_mut(Token::COMMA);
        }
        sql.push_mut(SQLChunk::ident_static(column));
        sql.push_mut(Token::EQ);
        self.write_to(sql);
    }

    /// Copies everything the value borrows.
    #[must_use]
    pub fn into_owned<'b>(self) -> ColumnValue<'b, V::At<'b>, T>
    where
        V: BorrowedParam,
    {
        ColumnValue::new(match self.content {
            Content::Param(param) => Content::Param(param.into_owned()),
            Content::Expr(sql) => Content::Expr(Box::new(sql.into_owned())),
        })
    }
}

// Written out so that nothing is asked of `T`.
impl<V: SQLParam, T> Clone for ColumnValue<'_, V, T> {
    fn clone(&self) -> Self {
        Self::new(self.content.clone())
    }
}

impl<V: SQLParam + fmt::Debug, T> fmt::Debug for ColumnValue<'_, V, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.content.fmt(f)
    }
}

/// Defines a dialect's field types of the insert and update models, with the
/// conversions that are the same in every dialect. A dialect adds the
/// conversions from Rust values.
#[doc(hidden)]
#[macro_export]
macro_rules! model_values {
    ($Insert:ident, $Update:ident, $Value:ident, $Dialect:ident, $Any:ty) => {
        /// One field of a generated insert model: left out, `NULL`, or a
        /// value.
        ///
        /// You rarely build this directly. The setters and `new` of a
        /// generated `InsertX` model convert their arguments into it. `T` is
        /// the column's Rust type.
        #[derive(Default)]
        pub enum $Insert<'a, V: $crate::SQLParam, T> {
            /// Leave the column out, so that it gets its database default.
            #[default]
            Omit,
            /// Insert `NULL`.
            Null,
            /// Insert a bound value or a placeholder.
            Value($crate::model::ColumnValue<'a, V, T>),
        }

        impl<'a, T> $Insert<'a, $Value<'a>, T> {
            /// Copies the data the value borrows, so it can be kept.
            #[must_use]
            pub fn into_owned(self) -> $Insert<'static, $Value<'static>, T> {
                match self {
                    Self::Omit => $Insert::Omit,
                    Self::Null => $Insert::Null,
                    Self::Value(value) => $Insert::Value(value.into_owned()),
                }
            }

            /// Appends the field's value in a row of `VALUES`, for the column
            /// at `index` of `table`.
            #[doc(hidden)]
            pub fn write_value(
                self,
                table: &$crate::TableRef,
                index: usize,
                sql: &mut $crate::SQL<'a, $Value<'a>>,
            ) {
                match self {
                    Self::Omit => sql.push_default(table, index),
                    Self::Null => {
                        $crate::model::ColumnValue::<_, T>::param($Value::Null).write_to(sql);
                    }
                    Self::Value(value) => value.write_to(sql),
                }
            }
        }

        impl<V: $crate::SQLParam, T> Clone for $Insert<'_, V, T> {
            fn clone(&self) -> Self {
                match self {
                    Self::Omit => Self::Omit,
                    Self::Null => Self::Null,
                    Self::Value(value) => Self::Value(value.clone()),
                }
            }
        }

        impl<V: $crate::SQLParam + ::core::fmt::Debug, T> ::core::fmt::Debug for $Insert<'_, V, T> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                match self {
                    Self::Omit => f.write_str("Omit"),
                    Self::Null => f.write_str("Null"),
                    Self::Value(value) => f.debug_tuple("Value").field(value).finish(),
                }
            }
        }

        impl<'a, T> From<$crate::Placeholder> for $Insert<'a, $Value<'a>, T> {
            fn from(placeholder: $crate::Placeholder) -> Self {
                Self::Value($crate::model::ColumnValue::placeholder(placeholder))
            }
        }

        impl<'a, T, M, N> From<$crate::TypedPlaceholder<M, N>> for $Insert<'a, $Value<'a>, T>
        where
            M: $crate::types::DataType,
            N: $crate::expr::Nullability,
        {
            fn from(placeholder: $crate::TypedPlaceholder<M, N>) -> Self {
                $crate::Placeholder::from(placeholder).into()
            }
        }

        /// One field of a generated update model: unchanged, `NULL`, or a new
        /// value.
        ///
        /// You rarely build this directly. The setters of a generated
        /// `UpdateX` model convert their arguments into it. `T` is the
        /// column's Rust type; `Target` and `TargetNull`, its SQL type and
        /// nullability, decide which expressions can be assigned.
        #[derive(Default)]
        pub enum $Update<
            'a,
            V: $crate::SQLParam,
            T,
            Target: $crate::types::DataType = $Any,
            TargetNull: $crate::expr::Nullability = $crate::expr::Null,
        > {
            /// Leave the column out of `SET`, so it keeps its value.
            #[default]
            Skip,
            /// Set the column to `NULL`.
            Null,
            /// Set the column to a bound value, a placeholder or an SQL
            /// expression.
            Value($crate::model::ColumnValue<'a, V, (T, Target, TargetNull)>),
        }

        impl<V, T, Target, TargetNull> $Update<'_, V, T, Target, TargetNull>
        where
            V: $crate::SQLParam,
            Target: $crate::types::DataType,
            TargetNull: $crate::expr::Nullability,
        {
            /// Returns `true` if the column is left out of `SET`.
            #[must_use]
            pub const fn is_skip(&self) -> bool {
                matches!(self, Self::Skip)
            }
        }

        impl<'a, T, Target, TargetNull> $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            Target: $crate::types::DataType,
            TargetNull: $crate::expr::Nullability,
        {
            /// Copies the data the value borrows, so it can be kept.
            #[must_use]
            pub fn into_owned(self) -> $Update<'static, $Value<'static>, T, Target, TargetNull> {
                match self {
                    Self::Skip => $Update::Skip,
                    Self::Null => $Update::Null,
                    Self::Value(value) => $Update::Value(value.into_owned()),
                }
            }

            /// Appends the field's assignment to `sql`, the ones before it in
            /// `SET`.
            #[doc(hidden)]
            pub fn write_assignment(
                self,
                column: &'static str,
                sql: &mut $crate::SQL<'a, $Value<'a>>,
            ) {
                let value = match self {
                    Self::Skip => return,
                    Self::Null => $crate::model::ColumnValue::param($Value::Null),
                    Self::Value(value) => value,
                };
                value.write_assignment(column, sql);
            }

            fn expression(sql: $crate::SQL<'a, $Value<'a>>) -> Self {
                Self::Value($crate::model::ColumnValue::sql(sql))
            }
        }

        impl<V, T, Target, TargetNull> Clone for $Update<'_, V, T, Target, TargetNull>
        where
            V: $crate::SQLParam,
            Target: $crate::types::DataType,
            TargetNull: $crate::expr::Nullability,
        {
            fn clone(&self) -> Self {
                match self {
                    Self::Skip => Self::Skip,
                    Self::Null => Self::Null,
                    Self::Value(value) => Self::Value(value.clone()),
                }
            }
        }

        impl<V, T, Target, TargetNull> ::core::fmt::Debug for $Update<'_, V, T, Target, TargetNull>
        where
            V: $crate::SQLParam + ::core::fmt::Debug,
            Target: $crate::types::DataType,
            TargetNull: $crate::expr::Nullability,
        {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                match self {
                    Self::Skip => f.write_str("Skip"),
                    Self::Null => f.write_str("Null"),
                    Self::Value(value) => f.debug_tuple("Value").field(value).finish(),
                }
            }
        }

        impl<'a, T, Target, TargetNull> From<$crate::Placeholder>
            for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            Target: $crate::types::DataType,
            TargetNull: $crate::expr::Nullability,
        {
            fn from(placeholder: $crate::Placeholder) -> Self {
                Self::Value($crate::model::ColumnValue::placeholder(placeholder))
            }
        }

        impl<'a, M, N, T, Target, TargetNull> From<$crate::TypedPlaceholder<M, N>>
            for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            M: $crate::types::DataType,
            N: $crate::expr::Nullability,
            Target: $crate::types::DataType + $crate::types::Assignable<M>,
            TargetNull: $crate::expr::Nullability + $crate::expr::AcceptsNullability<N>,
        {
            fn from(placeholder: $crate::TypedPlaceholder<M, N>) -> Self {
                $crate::Placeholder::from(placeholder).into()
            }
        }

        // The proposed row of `ON CONFLICT DO UPDATE`.
        impl<'a, C, T, Target, TargetNull, Actual, ActualNull> From<$crate::expr::Excluded<C>>
            for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            $crate::expr::Excluded<C>:
                $crate::expr::Expr<'a, $Value<'a>, SQLType = Actual, Nullable = ActualNull>,
            Target: $crate::types::DataType + $crate::types::Assignable<Actual>,
            TargetNull: $crate::expr::Nullability + $crate::expr::AcceptsNullability<ActualNull>,
            Actual: $crate::types::DataType,
            ActualNull: $crate::expr::Nullability,
        {
            fn from(value: $crate::expr::Excluded<C>) -> Self {
                Self::expression($crate::ToSQL::into_sql(value))
            }
        }

        impl<'a, T, Target, TargetNull, Actual, ActualNull, Sources>
            From<
                $crate::expr::SQLExpr<
                    'a,
                    $Value<'a>,
                    Actual,
                    ActualNull,
                    $crate::expr::Scalar,
                    Sources,
                >,
            > for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            Target: $crate::types::DataType + $crate::types::Assignable<Actual>,
            TargetNull: $crate::expr::Nullability + $crate::expr::AcceptsNullability<ActualNull>,
            Actual: $crate::types::DataType,
            ActualNull: $crate::expr::Nullability,
        {
            fn from(
                value: $crate::expr::SQLExpr<
                    'a,
                    $Value<'a>,
                    Actual,
                    ActualNull,
                    $crate::expr::Scalar,
                    Sources,
                >,
            ) -> Self {
                Self::expression($crate::expr::Expr::into_expr_sql(value))
            }
        }

        impl<'a, T, Target, TargetNull, L, R, Op, Actual, ActualNull>
            From<$crate::expr::ColumnBinOp<L, R, Op, $crate::$Dialect, Actual, ActualNull>>
            for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            Target: $crate::types::DataType + $crate::types::Assignable<Actual>,
            TargetNull: $crate::expr::Nullability + $crate::expr::AcceptsNullability<ActualNull>,
            Actual: $crate::types::DataType,
            ActualNull: $crate::expr::Nullability,
            $crate::expr::ColumnBinOp<L, R, Op, $crate::$Dialect, Actual, ActualNull>:
                $crate::ToSQL<'a, $Value<'a>>,
        {
            fn from(
                value: $crate::expr::ColumnBinOp<L, R, Op, $crate::$Dialect, Actual, ActualNull>,
            ) -> Self {
                Self::expression($crate::ToSQL::into_sql(value))
            }
        }

        impl<'a, T, Target, TargetNull, E, Actual, ActualNull>
            From<$crate::expr::ColumnNeg<E, $crate::$Dialect, Actual, ActualNull>>
            for $Update<'a, $Value<'a>, T, Target, TargetNull>
        where
            Target: $crate::types::DataType + $crate::types::Assignable<Actual>,
            TargetNull: $crate::expr::Nullability + $crate::expr::AcceptsNullability<ActualNull>,
            Actual: $crate::types::DataType,
            ActualNull: $crate::expr::Nullability,
            $crate::expr::ColumnNeg<E, $crate::$Dialect, Actual, ActualNull>:
                $crate::ToSQL<'a, $Value<'a>>,
        {
            fn from(
                value: $crate::expr::ColumnNeg<E, $crate::$Dialect, Actual, ActualNull>,
            ) -> Self {
                Self::expression($crate::ToSQL::into_sql(value))
            }
        }
    };
}
