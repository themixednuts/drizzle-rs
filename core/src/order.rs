//! ORDER BY terms.

use crate::derived::ProjectionOutput;
use crate::expr::ExprSources;
use crate::prelude::Vec;
use crate::row::{FieldOfColumn, SelectAs, SelectCols, SelectStar, SelectedExpressionList};
use crate::scope::{ListContains, ScopeHere, ScopeThere, Scoped, SourceColumns, WithoutColumns};
use crate::traits::{ColumnOf, SQLParam};
use crate::{Cons, SQL, ToSQL, Token};
use core::marker::PhantomData;

/// Sort direction of an `ORDER BY` term.
///
/// Usually written through [`asc`] and [`desc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderBy {
    /// Ascending order (`ASC`): smallest first.
    Asc,
    /// Descending order (`DESC`): largest first.
    Desc,
}

/// Renders `ASC` or `DESC`.
impl<'a, V: SQLParam + 'a> ToSQL<'a, V> for OrderBy {
    #[inline]
    fn to_sql(&self) -> SQL<'a, V> {
        SQL::token((*self).into())
    }
}

impl From<OrderBy> for Token {
    #[inline]
    fn from(direction: OrderBy) -> Self {
        match direction {
            OrderBy::Asc => Self::ASC,
            OrderBy::Desc => Self::DESC,
        }
    }
}

/// An expression with a sort direction, such as `"users"."age" DESC`; created
/// by [`asc`] or [`desc`].
///
/// `T` is the expression. To order by several, pass a tuple:
/// `order_by((asc(a), desc(b)))`. Terms over different columns have different
/// types; to choose between them at run time, erase the column with
/// [`erased`](Self::erased).
#[derive(Debug, Clone, Copy)]
pub struct OrderExpr<T> {
    value: T,
    direction: OrderBy,
}

impl<T> OrderExpr<T> {
    /// Forgets which column the term sorts by, and whether it aggregates. The
    /// type still records the tables it reads.
    ///
    /// Erased terms over one table have the same type, so they fit in a `Vec`
    /// or the branches of an `if`: `desc(sum(users.age)).erased()` next to
    /// `asc(users.name).erased()`. The GROUP BY checks skip them.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use drizzle_core::dialect::{Dialect, DialectTypes, SQLiteDialect as D};
    /// # use drizzle_core::{ColumnRef, SQL, SQLParam, expr::*};
    /// # #[derive(Clone, Debug)] struct Value(String);
    /// # impl SQLParam for Value { const DIALECT: Dialect = Dialect::SQLite; type DialectMarker = D; }
    /// # impl<X: ToString> From<X> for Value { fn from(v: X) -> Self { Value(v.to_string()) } }
    /// # impl From<Value> for std::borrow::Cow<'_, Value> { fn from(v: Value) -> Self { Self::Owned(v) } }
    /// # type C<X, N = NonNull> = &'static SQLExpr<'static, Value, X, N>;
    /// # fn col<X: drizzle_core::types::DataType, N: Nullability>(c: &'static str) -> C<X, N> { Box::leak(Box::new(SQLExpr::new(SQL::column(Box::leak(Box::new(ColumnRef::sql("users", c))))))) }
    /// # type Int = <D as DialectTypes>::Int; type Text = <D as DialectTypes>::Text; type Real = <D as DialectTypes>::Double;
    /// # struct Users { id: C<Int>, age: C<Int>, name: C<Text>, email: C<Text, Null>, score: C<Real, Null>, active: C<<D as DialectTypes>::Bool>, created_at: C<<D as DialectTypes>::Timestamp> }
    /// # let users = Users { id: col("id"), age: col("age"), name: col("name"), email: col("email"), score: col("score"), active: col("active"), created_at: col("created_at") };
    /// use drizzle_core::{asc, desc};
    /// # use drizzle_core::ToSQL;
    ///
    /// let newest_first = true;
    /// let mut terms = vec![asc(users.name).erased()];
    /// if newest_first {
    ///     terms.insert(0, desc(users.created_at).erased());
    /// }
    /// assert_eq!(
    ///     terms.to_sql().sql(),
    ///     r#""users"."created_at" DESC, "users"."name" ASC"#
    /// );
    /// ```
    #[must_use]
    pub fn erased<'a, V>(self) -> Ordered<'a, V, <T::Sources as WithoutColumns>::Tables<()>>
    where
        V: SQLParam + 'a,
        T: ToSQL<'a, V> + ExprSources<Sources: WithoutColumns>,
    {
        Ordered {
            sql: self.into_sql(),
            sources: PhantomData,
        }
    }
}

impl<'a, V, T> ToSQL<'a, V> for OrderExpr<T>
where
    V: SQLParam + 'a,
    T: ToSQL<'a, V>,
{
    fn to_sql(&self) -> SQL<'a, V> {
        self.value
            .to_sql()
            .without_aliases()
            .parens_if_subquery()
            .push(Token::from(self.direction))
    }

    fn into_sql(self) -> SQL<'a, V> {
        self.value
            .into_sql()
            .without_aliases()
            .parens_if_subquery()
            .push(Token::from(self.direction))
    }
}

impl<T: ExprSources> ExprSources for OrderExpr<T> {
    type Sources = T::Sources;
}

/// One rendered `ORDER BY` term whose column is no longer part of its type;
/// created by [`OrderExpr::erased`].
///
/// `S` records the tables the term reads, for the query's scope check.
#[derive(Debug, Clone)]
pub struct Ordered<'a, V: SQLParam, S> {
    sql: SQL<'a, V>,
    sources: PhantomData<fn() -> S>,
}

impl<'a, V: SQLParam, S> Ordered<'a, V, S> {
    /// Forgets which tables this term reads (see
    /// [`SQLExpr::unscoped`](crate::expr::SQLExpr::unscoped)).
    #[must_use]
    pub fn unscoped(self) -> Ordered<'a, V, ()> {
        Ordered {
            sql: self.sql,
            sources: PhantomData,
        }
    }
}

impl<'a, V: SQLParam, S> ToSQL<'a, V> for Ordered<'a, V, S> {
    fn to_sql(&self) -> SQL<'a, V> {
        self.sql.clone()
    }

    fn into_sql(self) -> SQL<'a, V> {
        self.sql
    }
}

impl<V: SQLParam, S> ExprSources for Ordered<'_, V, S> {
    type Sources = S;
}

/// A value that can be one `ORDER BY` term: an [`OrderExpr`], an [`Ordered`]
/// or raw [`SQL`].
///
/// Arrays and `Vec`s of one term type read that type's sources.
pub trait OrderTerm: ExprSources {}

impl<T: ExprSources> OrderTerm for OrderExpr<T> {}

impl<V: SQLParam, S> OrderTerm for Ordered<'_, V, S> {}

impl<V: SQLParam> OrderTerm for SQL<'_, V> {}

impl<T: OrderTerm, const N: usize> ExprSources for [T; N] {
    type Sources = T::Sources;
}

impl<T: OrderTerm> ExprSources for Vec<T> {
    type Sources = T::Sources;
}

/// Sorts by an expression in ascending order (`expr ASC`).
///
/// Accepts a column or any other expression and returns an [`OrderExpr`] term
/// for `order_by`.
///
/// # Examples
///
/// ```rust
/// # use drizzle_core::dialect::{Dialect, DialectTypes, SQLiteDialect as D};
/// # use drizzle_core::{ColumnRef, SQL, SQLParam, expr::*};
/// # #[derive(Clone, Debug)] struct Value(String);
/// # impl SQLParam for Value { const DIALECT: Dialect = Dialect::SQLite; type DialectMarker = D; }
/// # impl<X: ToString> From<X> for Value { fn from(v: X) -> Self { Value(v.to_string()) } }
/// # impl From<Value> for std::borrow::Cow<'_, Value> { fn from(v: Value) -> Self { Self::Owned(v) } }
/// # type C<X, N = NonNull> = &'static SQLExpr<'static, Value, X, N>;
/// # fn col<X: drizzle_core::types::DataType, N: Nullability>(c: &'static str) -> C<X, N> { Box::leak(Box::new(SQLExpr::new(SQL::column(Box::leak(Box::new(ColumnRef::sql("users", c))))))) }
/// # type Int = <D as DialectTypes>::Int; type Text = <D as DialectTypes>::Text; type Real = <D as DialectTypes>::Double;
/// # struct Users { id: C<Int>, age: C<Int>, name: C<Text>, email: C<Text, Null>, score: C<Real, Null>, active: C<<D as DialectTypes>::Bool>, created_at: C<<D as DialectTypes>::Timestamp> }
/// # let users = Users { id: col("id"), age: col("age"), name: col("name"), email: col("email"), score: col("score"), active: col("active"), created_at: col("created_at") };
/// use drizzle_core::{asc, desc};
/// # use drizzle_core::ToSQL;
///
/// assert_eq!(asc(users.age).to_sql().sql(), r#""users"."age" ASC"#);
///
/// // Several terms go in a tuple.
/// let terms = (desc(users.score), asc(users.name));
/// assert_eq!(terms.to_sql().sql(), r#""users"."score" DESC, "users"."name" ASC"#);
/// ```
pub const fn asc<T>(value: T) -> OrderExpr<T> {
    OrderExpr {
        value,
        direction: OrderBy::Asc,
    }
}

/// Sorts by an expression in descending order (`expr DESC`). See [`asc`].
///
/// # Examples
///
/// ```rust
/// # use drizzle_core::dialect::{Dialect, DialectTypes, SQLiteDialect as D};
/// # use drizzle_core::{ColumnRef, SQL, SQLParam, expr::*};
/// # #[derive(Clone, Debug)] struct Value(String);
/// # impl SQLParam for Value { const DIALECT: Dialect = Dialect::SQLite; type DialectMarker = D; }
/// # impl<X: ToString> From<X> for Value { fn from(v: X) -> Self { Value(v.to_string()) } }
/// # impl From<Value> for std::borrow::Cow<'_, Value> { fn from(v: Value) -> Self { Self::Owned(v) } }
/// # type C<X, N = NonNull> = &'static SQLExpr<'static, Value, X, N>;
/// # fn col<X: drizzle_core::types::DataType, N: Nullability>(c: &'static str) -> C<X, N> { Box::leak(Box::new(SQLExpr::new(SQL::column(Box::leak(Box::new(ColumnRef::sql("users", c))))))) }
/// # type Int = <D as DialectTypes>::Int; type Text = <D as DialectTypes>::Text; type Real = <D as DialectTypes>::Double;
/// # struct Users { id: C<Int>, age: C<Int>, name: C<Text>, email: C<Text, Null>, score: C<Real, Null>, active: C<<D as DialectTypes>::Bool>, created_at: C<<D as DialectTypes>::Timestamp> }
/// # let users = Users { id: col("id"), age: col("age"), name: col("name"), email: col("email"), score: col("score"), active: col("active"), created_at: col("created_at") };
/// use drizzle_core::desc;
/// # use drizzle_core::ToSQL;
///
/// assert_eq!(desc(users.age).to_sql().sql(), r#""users"."age" DESC"#);
/// ```
pub const fn desc<T>(value: T) -> OrderExpr<T> {
    OrderExpr {
        value,
        direction: OrderBy::Desc,
    }
}

/// The name of a SELECT output, for the ORDER BY of a set operation.
///
/// Made by [`output_alias`].
#[derive(Debug, Clone, Copy)]
pub struct OutputAlias(&'static str);

/// Refers to a named SELECT output in the ORDER BY of a set operation.
///
/// Give the output its name with `alias(expr, "name")` in the first query. The
/// name is not checked against the query, so a typo is only caught by the
/// database.
///
/// # Examples
///
/// ```rust
/// # use drizzle_core::dialect::{Dialect, DialectTypes, SQLiteDialect as D};
/// # use drizzle_core::{ColumnRef, SQL, SQLParam, expr::*};
/// # #[derive(Clone, Debug)] struct Value(String);
/// # impl SQLParam for Value { const DIALECT: Dialect = Dialect::SQLite; type DialectMarker = D; }
/// # impl<X: ToString> From<X> for Value { fn from(v: X) -> Self { Value(v.to_string()) } }
/// # impl From<Value> for std::borrow::Cow<'_, Value> { fn from(v: Value) -> Self { Self::Owned(v) } }
/// # type C<X, N = NonNull> = &'static SQLExpr<'static, Value, X, N>;
/// # fn col<X: drizzle_core::types::DataType, N: Nullability>(c: &'static str) -> C<X, N> { Box::leak(Box::new(SQLExpr::new(SQL::column(Box::leak(Box::new(ColumnRef::sql("users", c))))))) }
/// # type Int = <D as DialectTypes>::Int; type Text = <D as DialectTypes>::Text; type Real = <D as DialectTypes>::Double;
/// # struct Users { id: C<Int>, age: C<Int>, name: C<Text>, email: C<Text, Null>, score: C<Real, Null>, active: C<<D as DialectTypes>::Bool>, created_at: C<<D as DialectTypes>::Timestamp> }
/// # let users = Users { id: col("id"), age: col("age"), name: col("name"), email: col("email"), score: col("score"), active: col("active"), created_at: col("created_at") };
/// use drizzle_core::{asc, desc, output_alias};
/// # use drizzle_core::ToSQL;
///
/// let term: SQL<'_, Value> = desc(output_alias("label")).to_sql();
/// assert_eq!(term.sql(), r#""label" DESC"#);
///
/// let term: SQL<'_, Value> = asc(output_alias("total")).to_sql();
/// assert_eq!(term.sql(), r#""total" ASC"#);
/// ```
#[must_use]
pub const fn output_alias(name: &'static str) -> OutputAlias {
    OutputAlias(name)
}

impl<'a, V: SQLParam> ToSQL<'a, V> for OutputAlias {
    fn to_sql(&self) -> SQL<'a, V> {
        SQL::ident(self.0)
    }
}

/// An output alias names a SELECT output, not a FROM source.
impl ExprSources for OutputAlias {
    type Sources = ();
}

/// The ORDER BY of a simple SELECT, which can sort by any expression over its
/// sources.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ByRows;

/// The ORDER BY of a compound query (`UNION`, `INTERSECT`, `EXCEPT`), which
/// can only sort by output columns.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ByOutputs;

/// The terms of an ORDER BY clause, for a query ordered `By` ([`ByRows`] or
/// [`ByOutputs`]) that has the select marker `Marker`.
///
/// `Proof` is a witness type the compiler infers.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot order this query",
    label = "not an ORDER BY term for this query",
    note = "after a set operation (UNION, INTERSECT, EXCEPT), order by selected columns, or by \
            `output_alias(\"name\")` for an output with an alias; use `asc(..)`, `desc(..)` or a \
            tuple of them; raw SQL is not checked"
)]
pub trait OrderTerms<'a, V: SQLParam, By, Marker, Proof> {
    /// The sources the terms read, which must be in the query's scope.
    type Sources;

    /// Renders the terms, comma-separated.
    fn into_order_sql(self) -> SQL<'a, V>;
}

impl<'a, V, Terms, Marker> OrderTerms<'a, V, ByRows, Marker, ()> for Terms
where
    V: SQLParam,
    Terms: ToSQL<'a, V> + ExprSources,
{
    type Sources = Terms::Sources;

    fn into_order_sql(self) -> SQL<'a, V> {
        self.into_sql().parens_if_subquery()
    }
}

// The proof types differ, so that the compiler can tell these implementations
// apart.

/// Proof that one term sorts by an output column.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OutputTerm<Proof>(PhantomData<Proof>);

/// Proof that a term with a direction sorts by an output column.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Directed<Proof>(PhantomData<Proof>);

/// Proof that a term is raw SQL, which is not checked. `Direction` is `()` or,
/// with `asc` or `desc`, [`OrderBy`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Unchecked<Direction>(PhantomData<Direction>);

/// Proofs for the terms of a list.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Each<Proofs>(PhantomData<Proofs>);

impl<'a, V, Column, Marker, Proof> OrderTerms<'a, V, ByOutputs, Marker, OutputTerm<Proof>>
    for Column
where
    V: SQLParam,
    Column: OutputColumn<Marker, Proof>,
{
    type Sources = ();

    fn into_order_sql(self) -> SQL<'a, V> {
        SQL::ident(self.name())
    }
}

impl<'a, V, Column, Marker, Proof> OrderTerms<'a, V, ByOutputs, Marker, Directed<Proof>>
    for OrderExpr<Column>
where
    V: SQLParam + 'a,
    Column: OutputColumn<Marker, Proof>,
{
    type Sources = ();

    fn into_order_sql(self) -> SQL<'a, V> {
        SQL::ident(self.value.name()).push(Token::from(self.direction))
    }
}

impl<'a, V: SQLParam, Marker> OrderTerms<'a, V, ByOutputs, Marker, Unchecked<()>> for SQL<'a, V> {
    type Sources = ();

    fn into_order_sql(self) -> Self {
        self
    }
}

impl<'a, V, Marker> OrderTerms<'a, V, ByOutputs, Marker, Unchecked<OrderBy>>
    for OrderExpr<SQL<'a, V>>
where
    V: SQLParam + 'a,
{
    type Sources = ();

    fn into_order_sql(self) -> SQL<'a, V> {
        self.into_sql()
    }
}

impl<'a, V, Term, Marker, Proof, const N: usize> OrderTerms<'a, V, ByOutputs, Marker, Each<Proof>>
    for [Term; N]
where
    V: SQLParam,
    Term: OrderTerms<'a, V, ByOutputs, Marker, Proof>,
{
    type Sources = ();

    fn into_order_sql(self) -> SQL<'a, V> {
        SQL::join(self.into_iter().map(Term::into_order_sql), Token::COMMA)
    }
}

impl<'a, V, Term, Marker, Proof> OrderTerms<'a, V, ByOutputs, Marker, Each<Proof>> for Vec<Term>
where
    V: SQLParam,
    Term: OrderTerms<'a, V, ByOutputs, Marker, Proof>,
{
    type Sources = ();

    fn into_order_sql(self) -> SQL<'a, V> {
        SQL::join(self.into_iter().map(Term::into_order_sql), Token::COMMA)
    }
}

macro_rules! impl_output_order_tuple {
    ($($term:ident $proof:ident $index:tt),+) => {
        impl<'a, V, Marker, $($term, $proof),+>
            OrderTerms<'a, V, ByOutputs, Marker, Each<($($proof,)+)>> for ($($term,)+)
        where
            V: SQLParam,
            $($term: OrderTerms<'a, V, ByOutputs, Marker, $proof>,)+
        {
            type Sources = ();

            fn into_order_sql(self) -> SQL<'a, V> {
                SQL::join([$(self.$index.into_order_sql()),+], Token::COMMA)
            }
        }
    };
}

impl_output_order_tuple!(A PA 0);
impl_output_order_tuple!(A PA 0, B PB 1);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2, D PD 3);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2, D PD 3, E PE 4);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2, D PD 3, E PE 4, F PF 5);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2, D PD 3, E PE 4, F PF 5, G PG 6);
impl_output_order_tuple!(A PA 0, B PB 1, C PC 2, D PD 3, E PE 4, F PF 5, G PG 6, H PH 7);

/// An output column of a compound query whose first SELECT has the select
/// marker `Marker`: a column it selects, or an [`output_alias`].
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this query does not select `{Self}`",
    label = "not an output column of the first query",
    note = "after a set operation (UNION, INTERSECT, EXCEPT), only output columns can be used in \
            ORDER BY; for an output with an alias, use `output_alias(\"name\")`"
)]
pub trait OutputColumn<Marker, Proof> {
    /// The output's name.
    fn name(&self) -> &'static str;
}

impl<Marker> OutputColumn<Marker, ()> for OutputAlias {
    fn name(&self) -> &'static str {
        self.0
    }
}

/// Proof that a query selects a column.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Selected<Proof>(PhantomData<Proof>);

impl<Column, Cols, Scope, Used, Proof>
    OutputColumn<Scoped<SelectCols<Cols>, Scope, Used>, Selected<Proof>> for Column
where
    Column: ProjectionOutput,
    Cols: SelectedExpressionList,
    Cols::Expressions: ListContains<Column, Proof>,
{
    fn name(&self) -> &'static str {
        Column::output_name()
    }
}

impl<Column, Scope, Used, Proof> OutputColumn<Scoped<SelectStar, Scope, Used>, Selected<Proof>>
    for Column
where
    Column: ProjectionOutput,
    Scope: HasColumn<Column, Proof>,
{
    fn name(&self) -> &'static str {
        Column::output_name()
    }
}

/// A `FromRow` selector names each output after the field it fills.
impl<Column, R, Scope, Used> OutputColumn<Scoped<SelectAs<R>, Scope, Used>, Selected<()>> for Column
where
    R: FieldOfColumn<Column>,
{
    fn name(&self) -> &'static str {
        R::FIELD
    }
}

/// A source in the scope `Self` has the column `Column`, as `Proof` shows.
#[doc(hidden)]
pub trait HasColumn<Column, Proof> {}

impl<Source, Rest, Column> HasColumn<Column, ScopeHere> for Cons<Source, Rest>
where
    Source: SourceColumns,
    Column: ColumnOf<Source::Owner>,
{
}

impl<Source, Rest, Column, Proof> HasColumn<Column, ScopeThere<Proof>> for Cons<Source, Rest> where
    Rest: HasColumn<Column, Proof>
{
}
