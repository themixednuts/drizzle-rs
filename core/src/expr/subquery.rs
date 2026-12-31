//! The SQL type a subquery produces, for use in comparisons and `IN`.
//!
//! A one-column select has that column's SQL type; a select of several
//! columns has a tuple of their SQL types.

use crate::traits::{ListToTuple, SQLParam, TupleList};
use crate::types::DataType;
use crate::{Cons, Nil, TypeSet};

use super::Expr;

/// Maps a select marker (the type-level record of what a query selects) to
/// the SQL type the query produces as a subquery.
pub trait SubqueryType<'a, V: SQLParam> {
    /// SQL type of the subquery: the column's type, or a tuple of types.
    type SQLType: DataType;
}

impl<'a, V, Cols> SubqueryType<'a, V> for crate::row::SelectCols<Cols>
where
    V: SQLParam + 'a,
    Cols: TupleList<List: SubqueryType<'a, V>>,
{
    type SQLType = <Cols::List as SubqueryType<'a, V>>::SQLType;
}

impl<'a, V, E> SubqueryType<'a, V> for Cons<E, Nil>
where
    V: SQLParam + 'a,
    E: Expr<'a, V>,
{
    type SQLType = E::SQLType;
}

impl<'a, V, First, Second, Rest> SubqueryType<'a, V> for Cons<First, Cons<Second, Rest>>
where
    V: SQLParam + 'a,
    Self: SQLTypes<'a, V, Types: ListToTuple<Tuple: DataType>>,
{
    type SQLType = <<Self as SQLTypes<'a, V>>::Types as ListToTuple>::Tuple;
}

/// The SQL types of the expressions in the list `Self`, as a list.
#[doc(hidden)]
pub trait SQLTypes<'a, V: SQLParam> {
    type Types: TypeSet;
}

impl<V: SQLParam> SQLTypes<'_, V> for Nil {
    type Types = Self;
}

impl<'a, V, Head, Tail> SQLTypes<'a, V> for Cons<Head, Tail>
where
    V: SQLParam + 'a,
    Head: Expr<'a, V>,
    Tail: SQLTypes<'a, V>,
{
    type Types = Cons<Head::SQLType, Tail::Types>;
}

impl<'a, V, M, Scope, Used> SubqueryType<'a, V> for crate::row::Scoped<M, Scope, Used>
where
    V: SQLParam + 'a,
    M: SubqueryType<'a, V>,
{
    type SQLType = M::SQLType;
}
