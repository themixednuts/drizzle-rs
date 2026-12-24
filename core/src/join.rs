//! What the builders' join methods accept, and how a join clause renders.
//!
//! `.join(...)`, `.left_join(...)` and the other join methods take a
//! [`JoinArg`], in one of these forms:
//!
//! | Argument | Renders |
//! |----------|---------|
//! | `posts` | `JOIN posts ON` the one foreign key between the two tables |
//! | `(posts, eq(users.id, posts.author_id))` | `JOIN posts ON ...` |
//! | `(orders, using(orders.account_id))` | `JOIN orders USING (account_id)` |
//! | `natural(orders)` | `NATURAL JOIN orders` |

use crate::derived::ProjectionOutput;
use crate::expr::Expr;
use crate::scope::SourceColumns;
use crate::traits::{ColumnOf, SQLTableInfo};
use crate::types::BooleanLike;
use crate::{SQL, SQLChunk, ToSQL, Token, traits::SQLParam};

// =============================================================================
// Join Type Enum
// =============================================================================

/// The kind of a JOIN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JoinType {
    /// Plain `JOIN` (an inner join).
    #[default]
    Join,
    /// `INNER JOIN`.
    Inner,
    /// `LEFT JOIN`.
    Left,
    /// `RIGHT JOIN`.
    Right,
    /// `FULL JOIN`.
    Full,
    /// `CROSS JOIN`.
    Cross,
}

// =============================================================================
// Join Builder Struct
// =============================================================================

/// The JOIN keyword of a join clause, such as `NATURAL LEFT OUTER JOIN`.
///
/// Built with `const` methods, so it can be a constant. Renders through
/// [`ToSQL`].
///
/// # Examples
///
/// ```
/// use drizzle_core::{Join, SQL, ToSQL};
/// # use drizzle_core::{Dialect, SQLParam, SQLiteDialect};
/// # use std::borrow::Cow;
/// # #[derive(Debug, Clone, PartialEq)]
/// # struct Value(i64);
/// # impl SQLParam for Value {
/// #     const DIALECT: Dialect = Dialect::SQLite;
/// #     type DialectMarker = SQLiteDialect;
/// # }
/// # impl From<Value> for Cow<'_, Value> {
/// #     fn from(value: Value) -> Self { Cow::Owned(value) }
/// # }
///
/// let sql: SQL<'_, Value> = Join::new().left().outer().to_sql();
/// assert_eq!(sql.sql(), "LEFT OUTER JOIN");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Join {
    /// Adds `NATURAL`.
    pub natural: bool,
    /// The kind of join.
    pub join_type: JoinType,
    /// Adds `OUTER`. Only used for `LEFT`, `RIGHT` and `FULL`.
    pub outer: bool,
}

impl Join {
    /// Creates a plain `JOIN`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            natural: false,
            join_type: JoinType::Join,
            outer: false,
        }
    }

    /// Makes this a `NATURAL` join.
    #[must_use]
    pub const fn natural(mut self) -> Self {
        self.natural = true;
        self
    }

    /// Makes this an `INNER` join.
    #[must_use]
    pub const fn inner(mut self) -> Self {
        self.join_type = JoinType::Inner;
        self
    }

    /// Makes this a `LEFT` join.
    #[must_use]
    pub const fn left(mut self) -> Self {
        self.join_type = JoinType::Left;
        self
    }

    /// Makes this a `RIGHT` join.
    #[must_use]
    pub const fn right(mut self) -> Self {
        self.join_type = JoinType::Right;
        self
    }

    /// Makes this a `FULL` join.
    #[must_use]
    pub const fn full(mut self) -> Self {
        self.join_type = JoinType::Full;
        self
    }

    /// Makes this a `CROSS` join.
    #[must_use]
    pub const fn cross(mut self) -> Self {
        self.join_type = JoinType::Cross;
        self
    }

    /// Adds `OUTER` (`LEFT OUTER`, `RIGHT OUTER`, `FULL OUTER`). Ignored for
    /// other kinds.
    #[must_use]
    pub const fn outer(mut self) -> Self {
        self.outer = true;
        self
    }
}

impl<'a, V: SQLParam + 'a> ToSQL<'a, V> for Join {
    fn to_sql(&self) -> SQL<'a, V> {
        // Use pre-computed static strings to avoid Vec allocation
        let join_str = match (self.natural, self.join_type, self.outer) {
            // NATURAL variants
            (true, JoinType::Join, _) => "NATURAL JOIN",
            (true, JoinType::Inner, _) => "NATURAL INNER JOIN",
            (true, JoinType::Left, false) => "NATURAL LEFT JOIN",
            (true, JoinType::Left, true) => "NATURAL LEFT OUTER JOIN",
            (true, JoinType::Right, false) => "NATURAL RIGHT JOIN",
            (true, JoinType::Right, true) => "NATURAL RIGHT OUTER JOIN",
            (true, JoinType::Full, false) => "NATURAL FULL JOIN",
            (true, JoinType::Full, true) => "NATURAL FULL OUTER JOIN",
            (true, JoinType::Cross, _) => "NATURAL CROSS JOIN",
            // Non-NATURAL variants
            (false, JoinType::Join, _) => "JOIN",
            (false, JoinType::Inner, _) => "INNER JOIN",
            (false, JoinType::Left, false) => "LEFT JOIN",
            (false, JoinType::Left, true) => "LEFT OUTER JOIN",
            (false, JoinType::Right, false) => "RIGHT JOIN",
            (false, JoinType::Right, true) => "RIGHT OUTER JOIN",
            (false, JoinType::Full, false) => "FULL JOIN",
            (false, JoinType::Full, true) => "FULL OUTER JOIN",
            (false, JoinType::Cross, _) => "CROSS JOIN",
        };
        SQL::raw(join_str)
    }
}

/// A `(derived table, condition)` pair accepted by `JOIN LATERAL`.
#[doc(hidden)]
pub trait LateralArg<'a, V: SQLParam>: lateral_private::Arg {
    /// The source added to the query scope.
    type JoinedTable;
    /// Sources read by the `ON` condition (see [`crate::scope`]).
    type OnSources;

    /// Renders `<join> LATERAL <source> ON <condition>`.
    fn into_lateral_sql(self, join: Join) -> SQL<'a, V>;
}

impl<'a, V, Name, Projection, Query, Condition> LateralArg<'a, V>
    for (crate::Derived<'a, V, Name, Projection, Query>, Condition)
where
    V: SQLParam + 'a,
    Name: crate::Tag,
    Projection: crate::DerivedProjection<Name>,
    Query: ToSQL<'a, V>,
    Condition: crate::expr::Expr<'a, V>,
    Condition::SQLType: crate::types::BooleanLike,
{
    type JoinedTable = crate::Derived<'a, V, Name, Projection, Query>;
    type OnSources = Condition::Sources;

    fn into_lateral_sql(self, join: Join) -> SQL<'a, V> {
        let (source, condition) = self;
        join.to_sql()
            .push(Token::LATERAL)
            .append(source.into_sql())
            .push(Token::ON)
            .append(crate::helpers::condition(condition))
    }
}

/// A derived table accepted by `CROSS JOIN LATERAL`.
#[doc(hidden)]
pub trait LateralSource<'a, V: SQLParam>: lateral_private::Source {
    /// The source added to the query scope.
    type JoinedTable;

    /// Renders `CROSS JOIN LATERAL <source>`.
    fn into_cross_lateral_sql(self) -> SQL<'a, V>;
}

impl<'a, V, Name, Projection, Query> LateralSource<'a, V>
    for crate::Derived<'a, V, Name, Projection, Query>
where
    V: SQLParam + 'a,
    Name: crate::Tag,
    Projection: crate::DerivedProjection<Name>,
    Query: ToSQL<'a, V>,
{
    type JoinedTable = Self;

    fn into_cross_lateral_sql(self) -> SQL<'a, V> {
        Join::new()
            .cross()
            .to_sql()
            .push(Token::LATERAL)
            .append(self.into_sql())
    }
}

mod lateral_private {
    pub trait Arg {}
    pub trait Source {}

    impl<V, Name, Projection, Query, Condition> Arg
        for (crate::Derived<'_, V, Name, Projection, Query>, Condition)
    where
        V: crate::SQLParam,
    {
    }

    impl<V, Name, Projection, Query> Source for crate::Derived<'_, V, Name, Projection, Query> where
        V: crate::SQLParam
    {
    }
}

// =============================================================================
// Join sources
// =============================================================================

/// What a join can read rows from: a table, a view, a CTE, or an aliased
/// subquery.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot follow JOIN",
    label = "join a table, a view, a CTE, or an aliased subquery"
)]
pub trait JoinSource<'a, V: SQLParam> {
    /// The source this join adds to the query's scope.
    type JoinedTable;

    /// Renders the source.
    fn into_join_source_sql(self) -> SQL<'a, V>;
}

impl<'a, V: SQLParam, Table> JoinSource<'a, V> for Table
where
    Table: SQLTableInfo + ToSQL<'a, V>,
{
    type JoinedTable = Self;

    fn into_join_source_sql(self) -> SQL<'a, V> {
        self.into_sql()
    }
}

impl<'a, V, Name, Projection, Query> JoinSource<'a, V>
    for crate::Derived<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: crate::Tag,
    Projection: crate::DerivedProjection<Name>,
    Query: ToSQL<'a, V>,
{
    type JoinedTable = Self;

    fn into_join_source_sql(self) -> SQL<'a, V> {
        self.into_sql()
    }
}

impl<'a, V, Name, Projection, Query> JoinSource<'a, V>
    for &crate::cte::CTEView<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: crate::Tag,
    Projection: crate::DerivedProjection<Name>,
{
    type JoinedTable = Self;

    fn into_join_source_sql(self) -> SQL<'a, V> {
        self.to_sql()
    }
}

// =============================================================================
// Join arguments
// =============================================================================

/// What `.join(...)` and its variants accept. See the
/// [module docs](crate::join) for the forms.
///
/// `Via` is inferred. It says how the join matches rows: the direction of the
/// foreign key a bare table joins on ([`JoinKey`](crate::JoinKey)),
/// [`JoinExplicit`](crate::JoinExplicit), [`JoinUsing`] or [`JoinNatural`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not say how to join",
    label = "not a join argument",
    note = "pass a table with one foreign key to the last joined table, `(source, condition)`, `(source, using(column))`, or `natural(source)`",
    note = "the condition must be a boolean expression, such as `eq(users.id, posts.author_id)`"
)]
pub trait JoinArg<'a, V: SQLParam, FromTable, Via> {
    /// The source this join adds to the query's scope.
    type JoinedTable;

    /// Sources the `ON` condition reads (see [`scope`](crate::scope)).
    type OnSources;

    /// Renders the join with the given keyword.
    fn into_join_sql(self, join: Join) -> SQL<'a, V>;
}

/// The condition that matches the columns of the one foreign key between
/// `Joined` and `From`, whichever declares it.
#[doc(hidden)]
#[must_use]
pub fn foreign_key_condition<'a, V, Joined, From, Via>(joined: &Joined) -> SQL<'a, V>
where
    V: SQLParam,
    Joined: SQLTableInfo + crate::JoinKey<From, Via>,
    From: SQLTableInfo + Default,
{
    let from = From::default();
    let pairs = Joined::pairs();
    let mut condition = SQL::with_capacity_chunks(pairs.len().saturating_mul(8));
    for (index, pair) in pairs.iter().enumerate() {
        let (joined_column, from_column) = Joined::pair(pair);
        if index > 0 {
            condition.push_mut(Token::AND);
        }
        condition.push_mut(SQLChunk::ident_static(joined.name()));
        condition.push_mut(Token::DOT);
        condition.push_mut(SQLChunk::ident_static(joined_column));
        condition.push_mut(Token::EQ);
        condition.push_mut(SQLChunk::ident_static(from.name()));
        condition.push_mut(Token::DOT);
        condition.push_mut(SQLChunk::ident_static(from_column));
    }
    condition
}

impl<'a, V, Table, From, Via> JoinArg<'a, V, From, Via> for Table
where
    V: SQLParam,
    Table: SQLTableInfo + ToSQL<'a, V> + crate::JoinKey<From, Via>,
    From: SQLTableInfo + Default,
{
    type JoinedTable = Self;
    // The derived condition reads only the two joined tables.
    type OnSources = ();

    fn into_join_sql(self, join: Join) -> SQL<'a, V> {
        let condition = foreign_key_condition(&self);
        join.into_sql()
            .append(self.into_sql())
            .push(Token::ON)
            .append(condition)
    }
}

impl<'a, V, Source, Condition, From> JoinArg<'a, V, From, crate::JoinExplicit>
    for (Source, Condition)
where
    V: SQLParam + 'a,
    Source: JoinSource<'a, V>,
    Condition: Expr<'a, V, SQLType: BooleanLike>,
{
    type JoinedTable = Source::JoinedTable;
    type OnSources = Condition::Sources;

    fn into_join_sql(self, join: Join) -> SQL<'a, V> {
        let (source, condition) = self;
        join.into_sql()
            .append(source.into_join_source_sql())
            .push(Token::ON)
            .append(crate::helpers::condition(condition))
    }
}

/// [`JoinArg`] form: `(source, using(columns))`.
#[derive(Debug, Clone, Copy)]
pub struct JoinUsing;

/// [`JoinArg`] form: `natural(source)`.
#[derive(Debug, Clone, Copy)]
pub struct JoinNatural;

/// The `USING (columns)` of a join. Made by [`using`].
#[derive(Debug, Clone, Copy)]
pub struct Using<Columns>(Columns);

/// Joins on columns that have the same name in both tables:
/// `JOIN orders USING (account_id)`.
///
/// `columns` is a column of the joined table, or a tuple of them. The query
/// already joined so far must have columns of the same names; the database
/// checks that.
///
/// # Examples
///
/// ```ignore
/// use drizzle::core::using;
///
/// db.select((accounts.name, orders.total))
///     .from(accounts)
///     .left_join((orders, using(orders.account_id)));
/// // ... LEFT JOIN "orders" USING ("account_id")
/// ```
pub const fn using<Columns>(columns: Columns) -> Using<Columns> {
    Using(columns)
}

/// A list of columns of `Table`, for [`using`].
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`using(...)` takes columns of `{Table}`",
    label = "not a column of the joined table",
    note = "pass one column of the joined table, or a tuple of them"
)]
pub trait UsingColumns<Table> {
    /// The names of the columns.
    fn names() -> impl Iterator<Item = &'static str>;
}

impl<Table, Columns> UsingColumns<Table> for crate::row::SelectCols<Columns>
where
    Columns: crate::row::SelectedExpressionList,
    Columns::Expressions: ColumnListOf<Table>,
{
    fn names() -> impl Iterator<Item = &'static str> {
        Columns::Expressions::names()
    }
}

/// A type-level list of columns that all belong to `Table`.
#[doc(hidden)]
pub trait ColumnListOf<Table> {
    /// The names of the columns.
    fn names() -> impl Iterator<Item = &'static str>;
}

impl<Table> ColumnListOf<Table> for crate::Nil {
    fn names() -> impl Iterator<Item = &'static str> {
        core::iter::empty()
    }
}

impl<Table, Column, Rest> ColumnListOf<Table> for crate::Cons<Column, Rest>
where
    Column: ColumnOf<Table> + ProjectionOutput,
    Rest: ColumnListOf<Table>,
{
    fn names() -> impl Iterator<Item = &'static str> {
        core::iter::once(Column::output_name()).chain(Rest::names())
    }
}

impl<'a, V, Source, Columns, From> JoinArg<'a, V, From, JoinUsing> for (Source, Using<Columns>)
where
    V: SQLParam + 'a,
    Source: JoinSource<'a, V>,
    Source::JoinedTable: SourceColumns,
    Columns: crate::IntoSelectTarget<Marker: UsingColumns<<Source::JoinedTable as SourceColumns>::Owner>>,
{
    type JoinedTable = Source::JoinedTable;
    type OnSources = ();

    fn into_join_sql(self, join: Join) -> SQL<'a, V> {
        let (source, _) = self;
        let names = <Columns::Marker as UsingColumns<_>>::names();
        join.into_sql()
            .append(source.into_join_source_sql())
            .push(Token::USING)
            .append(SQL::join(names.map(|name| SQL::ident(name)), Token::COMMA).parens())
    }
}

/// A source to join on all the columns whose names both sides share. Made by
/// [`natural`].
#[derive(Debug, Clone, Copy)]
pub struct Natural<Source>(Source);

/// Joins on every column name both sides share: `NATURAL JOIN orders`.
///
/// Adding a column to either table can change what the join matches; prefer
/// [`using`] or a condition when the tables may grow.
///
/// # Examples
///
/// ```ignore
/// use drizzle::core::natural;
///
/// db.select((accounts.name, orders.total)).from(accounts).left_join(natural(orders));
/// // ... NATURAL LEFT JOIN "orders"
/// ```
pub const fn natural<Source>(source: Source) -> Natural<Source> {
    Natural(source)
}

impl<'a, V, Source, From> JoinArg<'a, V, From, JoinNatural> for Natural<Source>
where
    V: SQLParam,
    Source: JoinSource<'a, V>,
{
    type JoinedTable = Source::JoinedTable;
    type OnSources = ();

    fn into_join_sql(self, join: Join) -> SQL<'a, V> {
        join.natural()
            .into_sql()
            .append(self.0.into_join_source_sql())
    }
}
