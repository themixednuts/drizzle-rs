//! GROUP BY checks.
//!
//! A query that groups its rows, or that selects an aggregate, returns one
//! row per group. Everything else it selects must then have one value per
//! group. An expression does when:
//!
//! - it is an aggregate (`count(...)`, `max(...)`);
//! - every column it reads is grouped, or belongs to a table grouped by its
//!   primary key: `users.name`, `lower(users.name)`, a correlated subquery;
//! - it reads no column of the query: a constant, raw SQL, a subquery;
//! - the same expression is in the GROUP BY list.
//!
//! [`IntoGroupBy`] describes a GROUP BY list as a [`GroupedBy`] type, and
//! [`MarkerAggValidFor`] checks a selection against it.

use core::marker::PhantomData;

use super::{Scoped, SelectAs, SelectCols, SelectExpr, SelectStar, SelectTableFields, TableFields};
use crate::expr::{
    AggregateKind, AliasedExpr, AllAgg, AllScalar, ColumnBinOp, ColumnNeg, ExprSources,
    HasAggStatus, MixedAgg, NamedExpr, NonNull, Null, Nullability, SQLExpr, Scalar,
};
use crate::scope::{
    Aggregated, AliasKey, AnyColumn, At, Checked, Coalesce, ColumnsRead, False, FoundIn,
    KeyedColumn, NoAggregates, Outside, QueryCheck, SameColumn, ScopeEntry, ScopeHere, ScopeThere,
    SourceColumns, SourcesIn, Src, TableKey, True, Windowed,
};
use crate::traits::TupleList;
use crate::types::DataType;
use crate::{Concat, Cons, Nil, SQL, SQLParam, Tag, ToSQL};

// =============================================================================
// GROUP BY lists
// =============================================================================

/// What a query is grouped by.
///
/// - `Tables`: tables grouped by their primary key. Every other column of
///   such a table depends on the key (SQL:1999 functional dependency), so all
///   of its columns may be selected.
/// - `Columns`: the other grouped columns.
/// - `Exprs`: grouped expressions, such as `lower(users.name)`.
///
/// Grouping by the bare primary key also lets the database read groups in key
/// order instead of sorting the whole result, which helps
/// `GROUP BY ... ORDER BY pk LIMIT n`.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupedBy<Tables = Nil, Columns = Nil, Exprs = Nil>(
    PhantomData<(Tables, Columns, Exprs)>,
);

/// The grouping of `SELECT DISTINCT` without GROUP BY: rows are not grouped,
/// but each one can stand for several.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DistinctRows;

/// The grouping of `SELECT DISTINCT ON`: each row is one of several, and
/// ORDER BY, which may read any column, decides which. The ON list reads
/// `Sources`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DistinctOnRows<Sources = ()>(PhantomData<Sources>);

/// The grouping of `SELECT DISTINCT ON` with the GROUP BY `Groups`. The ON
/// list reads `Sources`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DistinctOnGroups<Sources, Groups>(PhantomData<(Sources, Groups)>);

/// The grouping of `SELECT DISTINCT` with the GROUP BY `Groups`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DistinctGroups<Groups>(PhantomData<Groups>);

/// The grouping of a compound query: that of its left query, and the selection
/// and grouping of the operand added to it.
///
/// Each query of a compound groups its own rows, so each is checked by itself.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CompoundGroups<Left, Marker, Grouped>(PhantomData<(Left, Marker, Grouped)>);

/// Something that can be passed to `.group_by()`: a column, an expression,
/// raw SQL, or a tuple of them.
///
/// The table macros implement this for each column.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used in GROUP BY",
    label = "expected a column, a scalar expression, or a tuple of them"
)]
pub trait IntoGroupBy<'a, V: SQLParam + 'a>: ToSQL<'a, V> + ExprSources {
    /// What `Self` groups by, as a [`GroupedBy`].
    type Grouped;
}

impl<'a, V, T> IntoGroupBy<'a, V> for &T
where
    V: SQLParam + 'a,
    T: IntoGroupBy<'a, V>,
{
    type Grouped = T::Grouped;
}

impl<'a, V, T, N, S> IntoGroupBy<'a, V> for SQLExpr<'a, V, T, N, Scalar, S>
where
    V: SQLParam + 'a,
    T: DataType,
    N: Nullability,
{
    type Grouped = GroupedBy<Nil, Nil, Cons<Self, Nil>>;
}

impl<'a, V, Lhs, Rhs, Op, D, T, N> IntoGroupBy<'a, V> for ColumnBinOp<Lhs, Rhs, Op, D, T, N>
where
    V: SQLParam + 'a,
    Self: ToSQL<'a, V> + ExprSources,
{
    type Grouped = GroupedBy<Nil, Nil, Cons<Self, Nil>>;
}

impl<'a, V, C, D, T, N> IntoGroupBy<'a, V> for ColumnNeg<C, D, T, N>
where
    V: SQLParam + 'a,
    Self: ToSQL<'a, V> + ExprSources,
{
    type Grouped = GroupedBy<Nil, Nil, Cons<Self, Nil>>;
}

impl<'a, V, E> IntoGroupBy<'a, V> for AliasedExpr<E>
where
    V: SQLParam + 'a,
    E: IntoGroupBy<'a, V>,
{
    type Grouped = E::Grouped;
}

impl<'a, V, E, Name> IntoGroupBy<'a, V> for NamedExpr<E, Name>
where
    V: SQLParam + 'a,
    E: IntoGroupBy<'a, V>,
    Name: Tag,
{
    type Grouped = E::Grouped;
}

/// Raw SQL can group by anything, so it makes no typed column selectable.
impl<'a, V: SQLParam + 'a> IntoGroupBy<'a, V> for SQL<'a, V> {
    type Grouped = GroupedBy;
}

/// Joins two [`GroupedBy`]s.
#[doc(hidden)]
pub trait AndGroupedBy<Rest> {
    type Grouped;
}

impl<T1, C1, E1, T2, C2, E2> AndGroupedBy<GroupedBy<T2, C2, E2>> for GroupedBy<T1, C1, E1>
where
    T1: Concat<T2>,
    C1: Concat<C2>,
    E1: Concat<E2>,
{
    type Grouped = GroupedBy<T1::Output, C1::Output, E1::Output>;
}

/// Joins a `Cons` list of [`GroupedBy`]s into one.
///
/// The tuple impls below go through this list instead of recursing into
/// shorter tuples, which takes the compiler too long for wide tuples.
#[doc(hidden)]
pub trait JoinGroupedBy {
    type Grouped;
}

impl JoinGroupedBy for Nil {
    type Grouped = GroupedBy;
}

impl<Head, Tail> JoinGroupedBy for Cons<Head, Tail>
where
    Tail: JoinGroupedBy,
    Head: AndGroupedBy<Tail::Grouped>,
{
    type Grouped = Head::Grouped;
}

macro_rules! impl_into_group_by_tuple {
    ($($T:ident),+; $($idx:tt),+) => {
        impl<'a, V, $($T),+> IntoGroupBy<'a, V> for ($($T,)+)
        where
            V: SQLParam + 'a,
            $($T: IntoGroupBy<'a, V>,)+
            impl_into_group_by_tuple!(@list $($T),+): JoinGroupedBy,
        {
            type Grouped =
                <impl_into_group_by_tuple!(@list $($T),+) as JoinGroupedBy>::Grouped;
        }
    };
    (@list) => { Nil };
    (@list $T:ident $(, $rest:ident)*) => {
        Cons<<$T as IntoGroupBy<'a, V>>::Grouped, impl_into_group_by_tuple!(@list $($rest),*)>
    };
}

with_col_sizes!(impl_into_group_by_tuple);

/// What an expression is matched as when looking for it in a GROUP BY list.
///
/// A named expression (`AliasedExpr<E>`, `NamedExpr<E, Name>`) matches as `E`;
/// any other expression matches as itself.
pub trait GroupByIdentity {
    /// The type looked up in the GROUP BY list.
    type Identity;
}

impl<E: GroupByIdentity> GroupByIdentity for AliasedExpr<E> {
    type Identity = E::Identity;
}

impl<E: GroupByIdentity, Name> GroupByIdentity for NamedExpr<E, Name> {
    type Identity = E::Identity;
}

impl<V: SQLParam, T, N, A, S> GroupByIdentity for SQLExpr<'_, V, T, N, A, S>
where
    T: DataType,
    N: Nullability,
    A: AggregateKind,
{
    type Identity = Self;
}

impl<Lhs, Rhs, Op, D, T, N> GroupByIdentity for ColumnBinOp<Lhs, Rhs, Op, D, T, N> {
    type Identity = Self;
}

impl<C, D, T, N> GroupByIdentity for ColumnNeg<C, D, T, N> {
    type Identity = Self;
}

// =============================================================================
// Reading only grouped columns
// =============================================================================

/// The column `Column` is in the grouped columns `Self`, as `Witness` proves.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Column}` is read outside of an aggregate but is not in GROUP BY",
    label = "this column must appear in .group_by(...) or be wrapped in an aggregate function",
    note = "with GROUP BY or an aggregate, every column that SELECT, HAVING, ORDER BY and \
            DISTINCT ON read outside of an aggregate must be in GROUP BY, unless its table is \
            grouped by its primary key (`.group_by(table.pk)`); that needs a key of one column"
)]
pub trait GroupedColumn<Column, Witness> {}

impl<Head, Tail> GroupedColumn<Head, ScopeHere> for Cons<Head, Tail> {}

impl<Head, Tail, Column, Witness> GroupedColumn<Column, ScopeThere<Witness>> for Cons<Head, Tail> where
    Tail: GroupedColumn<Column, Witness>
{
}

/// Every column in the sources tree `Self` has one value per group: it is in
/// `Columns`, or its table is in `Tables` or `Inner`.
///
/// `Inner` holds the sources of the subqueries around `Self`.
#[doc(hidden)]
pub trait GroupedSources<Inner, Tables, Columns, Proof> {}

impl<Inner, Tables, Columns> GroupedSources<Inner, Tables, Columns, ()> for () {}
impl<Inner, Tables, Columns> GroupedSources<Inner, Tables, Columns, ()> for NonNull {}
impl<Inner, Tables, Columns> GroupedSources<Inner, Tables, Columns, ()> for Null {}

impl<Inner, Tables, Columns, A, B, ProofA, ProofB>
    GroupedSources<Inner, Tables, Columns, (ProofA, ProofB)> for (A, B)
where
    A: GroupedSources<Inner, Tables, Columns, ProofA>,
    B: GroupedSources<Inner, Tables, Columns, ProofB>,
{
}

impl<Inner, Tables, Columns, A, B, ProofA, ProofB>
    GroupedSources<Inner, Tables, Columns, (ProofA, ProofB)> for Coalesce<A, B>
where
    A: GroupedSources<Inner, Tables, Columns, ProofA>,
    B: GroupedSources<Inner, Tables, Columns, ProofB>,
{
}

impl<Inner, Tables, Columns, Scope, S, Proof> GroupedSources<Inner, Tables, Columns, Proof>
    for At<Scope, S>
where
    Scope: Concat<Inner>,
    S: GroupedSources<Scope::Output, Tables, Columns, Proof>,
{
}

impl<Inner, Tables, Columns, T, Column, Proof> GroupedSources<Inner, Tables, Columns, Proof>
    for Src<T, Column>
where
    T: ScopeEntry,
    T::Key: GroupedKey<Inner, Tables, Columns, Column, Proof>,
{
}

/// An aggregate has one value per group, whatever it reads.
impl<Inner, Tables, Columns, S> GroupedSources<Inner, Tables, Columns, ()> for Aggregated<S> {}

/// A window function runs over the grouped rows, so it reads grouped values.
impl<Inner, Tables, Columns, S, Proof> GroupedSources<Inner, Tables, Columns, Proof> for Windowed<S> where
    S: GroupedSources<Inner, Tables, Columns, Proof>
{
}

/// The column isn't known, so it isn't checked.
impl<Inner, Tables, Columns, T> GroupedSources<Inner, Tables, Columns, ()> for AnyColumn<T> {}

/// `Column`, read from the source with key `Self`, has one value per group.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Column}` is read outside of an aggregate but is not in GROUP BY",
    label = "this column must appear in .group_by(...) or be wrapped in an aggregate function"
)]
pub trait GroupedKey<Inner, Tables, Columns, Column, Proof> {}

macro_rules! grouped_key {
    ($($key:ident<$($param:ident),+>),+) => {$(
        impl<Inner, Tables, Columns, Column, $($param,)+ Proof>
            GroupedKey<Inner, Tables, Columns, Column, Proof> for $key<$($param),+>
        where
            Inner: Concat<Tables>,
            Self: FoundIn<Inner::Output>,
            <Self as FoundIn<Inner::Output>>::Out: FoundOrGrouped<Cons<Column, Nil>, Columns, Proof>,
        {
        }
    )+};
}

grouped_key!(TableKey<Name, Table>, AliasKey<Name>);

impl<Inner, Tables, Columns, Check> GroupedSources<Inner, Tables, Columns, ()> for Checked<Check> {}

impl<Known, Check> ReadsOnly<Known> for Checked<Check> {
    type Out = True;
}

/// Whether the sources tree `Self` reads only the sources in `Known`:
/// `Out` is [`True`] or [`False`].
#[doc(hidden)]
pub trait ReadsOnly<Known> {
    type Out;
}

impl<Known> ReadsOnly<Known> for () {
    type Out = True;
}

impl<Known> ReadsOnly<Known> for NonNull {
    type Out = True;
}

impl<Known> ReadsOnly<Known> for Null {
    type Out = True;
}

impl<Known, T, Column> ReadsOnly<Known> for Src<T, Column>
where
    T: ScopeEntry,
    T::Key: FoundIn<Known>,
{
    type Out = <T::Key as FoundIn<Known>>::Out;
}

impl<Known, T> ReadsOnly<Known> for AnyColumn<T>
where
    T: ScopeEntry,
    T::Key: FoundIn<Known>,
{
    type Out = <T::Key as FoundIn<Known>>::Out;
}

impl<Known, S> ReadsOnly<Known> for Aggregated<S> {
    type Out = True;
}

impl<Known, S: ReadsOnly<Known>> ReadsOnly<Known> for Windowed<S> {
    type Out = S::Out;
}

impl<Known, A, B> ReadsOnly<Known> for (A, B)
where
    A: ReadsOnly<Known>,
    A::Out: AndReadsOnly<B, Known>,
{
    type Out = <A::Out as AndReadsOnly<B, Known>>::Out;
}

impl<Known, A, B> ReadsOnly<Known> for Coalesce<A, B>
where
    (A, B): ReadsOnly<Known>,
{
    type Out = <(A, B) as ReadsOnly<Known>>::Out;
}

impl<Known, Scope, S> ReadsOnly<Known> for At<Scope, S>
where
    Scope: Concat<Known>,
    S: ReadsOnly<Scope::Output>,
{
    type Out = S::Out;
}

/// Looks at `B` only when `Self` is [`True`].
#[doc(hidden)]
pub trait AndReadsOnly<B, Known> {
    type Out;
}

impl<B: ReadsOnly<Known>, Known> AndReadsOnly<B, Known> for True {
    type Out = B::Out;
}

impl<B, Known> AndReadsOnly<B, Known> for False {
    type Out = Self;
}

// =============================================================================
// One selected expression
// =============================================================================

/// GROUP BY proof: the expression has an aggregate in it, and what it reads
/// outside of the aggregate has one value per group as `Proof` shows.
pub struct AggSkip<Proof = ()>(PhantomData<Proof>);

/// GROUP BY proof: the expression is not an aggregate, and has one value per
/// group as `Proof` shows.
pub struct ScalarCheck<Proof>(PhantomData<Proof>);

/// The selected expression `Self` has one value per group of `Grouped`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is selected in a query with groups but is not grouped",
    label = "this query, or a subquery in it, mixes aggregated and ungrouped columns",
    note = "add the column to `.group_by(...)`, or wrap it in an aggregate such as `max(...)`"
)]
pub trait SingleColGroupCheck<Grouped, Proof> {}

impl<E, Tables, Columns, Proof> SingleColGroupCheck<GroupedBy<Tables, Columns>, AggSkip<Proof>>
    for E
where
    E: HasAggStatus<Status = AllAgg> + ExprSources,
    E::Sources: GroupedSources<Nil, Tables, Columns, Proof>,
{
}

/// The rest of the expression can be one of the grouped expressions, which its
/// type does not tell, so it is not checked.
impl<E, Tables, Columns, Head, Tail>
    SingleColGroupCheck<GroupedBy<Tables, Columns, Cons<Head, Tail>>, AggSkip> for E
where
    E: HasAggStatus<Status = AllAgg>,
{
}

impl<E, Tables, Columns, Exprs, Proof>
    SingleColGroupCheck<GroupedBy<Tables, Columns, Exprs>, ScalarCheck<Proof>> for E
where
    E: HasAggStatus<Status = AllScalar> + ExprSources,
    Exprs: GroupedExprs<E, Tables, Columns, Proof>,
{
}

/// The scalar expression `E` has one value per group when `Self` are the
/// grouped expressions.
///
/// Without grouped expressions, `E` may read any grouped column. With them,
/// an expression that reads columns must itself be in the GROUP BY list:
/// `(name, lower(name))` grouped by both would otherwise be valid for two
/// reasons, and the compiler accepts only one proof.
#[doc(hidden)]
pub trait GroupedExprs<E, Tables, Columns, Proof> {}

impl<E, Tables, Columns, Proof> GroupedExprs<E, Tables, Columns, Proof> for Nil
where
    E: ExprSources,
    E::Sources: GroupedSources<Self, Tables, Columns, Proof>,
{
}

impl<E, Tables, Columns, Head, Tail, Proof> GroupedExprs<E, Tables, Columns, Proof>
    for Cons<Head, Tail>
where
    E: ExprSources,
    E::Sources: ReadsOnly<Tables>,
    Columns: Concat<Self>,
    <E::Sources as ReadsOnly<Tables>>::Out: KnownOrListed<E, Columns::Output, Proof>,
{
}

/// [`True`] accepts the expression `E`; [`False`] needs it in `List`.
#[doc(hidden)]
pub trait KnownOrListed<E, List, Proof> {}

impl<E, List> KnownOrListed<E, List, ()> for True {}

impl<E, List, Witness> KnownOrListed<E, List, Witness> for False
where
    E: GroupByIdentity,
    List: GroupedColumn<E::Identity, Witness>,
{
}

/// Every expression of the list `Self` has one value per group of `Grouped`.
///
/// `Proof` is a witness type the compiler infers.
#[doc(hidden)]
pub trait ScalarColumnsIn<Grouped, Proof> {}

impl<Grouped> ScalarColumnsIn<Grouped, ()> for Nil {}

impl<Head, Tail, Grouped, HeadProof, TailProof> ScalarColumnsIn<Grouped, (HeadProof, TailProof)>
    for Cons<Head, Tail>
where
    Head: SingleColGroupCheck<Grouped, HeadProof>,
    Tail: ScalarColumnsIn<Grouped, TailProof>,
{
}

// =============================================================================
// Whole sources: SELECT * and FromRow selectors
// =============================================================================

/// The columns `Selected` of the source `Self` have one value per group.
#[doc(hidden)]
pub trait SourceGrouped<Selected, Tables, Columns, Proof> {}

impl<Source, Selected, Tables, Columns, Proof> SourceGrouped<Selected, Tables, Columns, Proof>
    for Source
where
    Source: ScopeEntry,
    Source::Key: FoundIn<Tables>,
    <Source::Key as FoundIn<Tables>>::Out: FoundOrGrouped<Selected, Columns, Proof>,
{
}

/// [`True`] accepts any columns; [`False`] needs all of `Selected` to be
/// grouped.
#[doc(hidden)]
pub trait FoundOrGrouped<Selected, Columns, Proof> {}

impl<Selected, Columns> FoundOrGrouped<Selected, Columns, ()> for True {}

impl<Columns> FoundOrGrouped<Nil, Columns, ()> for False {}

impl<Head, Tail, Columns, HeadProof, TailProof>
    FoundOrGrouped<Cons<Head, Tail>, Columns, (HeadProof, TailProof)> for False
where
    Columns: GroupedColumn<Head, HeadProof>,
    Self: FoundOrGrouped<Tail, Columns, TailProof>,
{
}

/// `SELECT *` over the scope `Self` has one value per group in every column.
#[doc(hidden)]
pub trait StarGrouped<Tables, Columns, Proof> {}

impl<Tables, Columns> StarGrouped<Tables, Columns, ()> for Nil {}

impl<Source, Rest, Tables, Columns, Proof, RestProof>
    StarGrouped<Tables, Columns, (Proof, RestProof)> for Cons<Source, Rest>
where
    Source: SourceColumns + SourceGrouped<Source::Columns, Tables, Columns, Proof>,
    Rest: StarGrouped<Tables, Columns, RestProof>,
{
}

/// Every column a `FromRow` selector reads (its [`SelectTableFields`] list
/// `Self`) has one value per group.
#[doc(hidden)]
pub trait TableFieldsGrouped<Tables, Columns, Proof> {}

impl<Tables, Columns> TableFieldsGrouped<Tables, Columns, ()> for Nil {}

impl<Source, Fields, Selected, Tail, Tables, Columns, Proof, TailProof>
    TableFieldsGrouped<Tables, Columns, (Proof, TailProof)>
    for Cons<TableFields<Source, Fields, Selected>, Tail>
where
    Source: SourceGrouped<Selected, Tables, Columns, Proof>,
    Tail: TableFieldsGrouped<Tables, Columns, TailProof>,
{
}

// =============================================================================
// MarkerAggValidFor — the bound on terminal methods
// =============================================================================

/// The selection is valid for the query's GROUP BY.
///
/// `.all()`, `.get()` and `.rows()` require this bound.
///
/// - `Grouped = ()` (no GROUP BY): an explicit SELECT list with an aggregate
///   collapses to one row, so its other expressions must be aggregates too, or
///   read no column of the query (constants, raw SQL, uncorrelated
///   subqueries). Every other selection is accepted.
/// - `Grouped = GroupedBy<...>`: every selected value must have one value per
///   group (see [`SingleColGroupCheck`]). `SELECT *` and `FromRow` selectors
///   are checked column by column.
///
/// A column of a query around a subquery has one value for the whole subquery.
/// `Outer` is the scope of those queries.
///
/// Raw SQL selections are not checked, and neither is a `FromRow` struct whose
/// fields name no table column.
#[diagnostic::on_unimplemented(
    message = "non-aggregate column in SELECT is not in GROUP BY",
    label = "add this column to .group_by(...) or wrap it in an aggregate function"
)]
pub trait MarkerAggValidFor<Grouped, Proof = (), Outer = Nil> {}

// A statement without a SELECT list, such as DELETE, has nothing to group.
impl MarkerAggValidFor<()> for () {}

impl<Scope, Used, Outer> MarkerAggValidFor<(), (), Outer> for Scoped<SelectStar, Scope, Used> {}

impl<R, Scope, Used, Outer> MarkerAggValidFor<(), (), Outer> for Scoped<SelectAs<R>, Scope, Used> {}

impl<Scope, Used, Cols, Proof, Outer> MarkerAggValidFor<(), Proof, Outer>
    for Scoped<SelectCols<Cols>, Scope, Used>
where
    Cols: HasAggStatus,
    Cols::Status: UngroupedList<Cols, Proof, Scope>,
{
}

impl<Grouped, Scope, Used, Outer> MarkerAggValidFor<Grouped, (), Outer>
    for Scoped<SelectExpr, Scope, Used>
{
}

impl<Tables, Columns, Exprs, Scope, Used, Proof, Outer>
    MarkerAggValidFor<GroupedBy<Tables, Columns, Exprs>, Proof, Outer>
    for Scoped<SelectStar, Scope, Used>
where
    Scope: StarGrouped<Tables, Columns, Proof>,
{
}

impl<Tables, Columns, Exprs, R, Scope, Used, Proof, Outer>
    MarkerAggValidFor<GroupedBy<Tables, Columns, Exprs>, Proof, Outer>
    for Scoped<SelectAs<R>, Scope, Used>
where
    R: SelectTableFields,
    R::TableFields: TableFieldsGrouped<Tables, Columns, Proof>,
{
}

impl<Tables, Columns, Exprs, Cols, Scope, Used, Proof, Outer>
    MarkerAggValidFor<GroupedBy<Tables, Columns, Exprs>, Proof, Outer>
    for Scoped<SelectCols<Cols>, Scope, Used>
where
    Tables: crate::TypeSet,
    Cols:
        TupleList<List: ScalarColumnsIn<GroupedBy<Outside<Scope, Tables>, Columns, Exprs>, Proof>>,
{
}

impl<M, Scope, Used, Proof, Outer> MarkerAggValidFor<DistinctRows, (Proof,), Outer>
    for Scoped<M, Scope, Used>
where
    Self: MarkerAggValidFor<(), Proof, Outer>,
{
}

impl<Groups, M, Scope, Used, Proof, Outer>
    MarkerAggValidFor<DistinctGroups<Groups>, (Proof,), Outer> for Scoped<M, Scope, Used>
where
    Self: MarkerAggValidFor<Groups, Proof, Outer>,
{
}

impl<Sources, M, Scope, Used, Proof, OnProof, OnScope, Outer>
    MarkerAggValidFor<DistinctOnRows<Sources>, (Proof, OnProof, OnScope), Outer>
    for Scoped<M, Scope, Used>
where
    Self: MarkerAggValidFor<(), Proof, Outer> + ClauseGrouped<(), Sources, OnProof>,
    Scope: Concat<Outer>,
    Sources: SourcesIn<Scope::Output, OnScope>,
{
}

impl<Sources, Groups, M, Scope, Used, Proof, OnProof, OnScope, Outer>
    MarkerAggValidFor<DistinctOnGroups<Sources, Groups>, (Proof, OnProof, OnScope), Outer>
    for Scoped<M, Scope, Used>
where
    Self: MarkerAggValidFor<Groups, Proof, Outer> + ClauseGrouped<Groups, Sources, OnProof>,
    Scope: Concat<Outer>,
    Sources: SourcesIn<Scope::Output, OnScope>,
{
}

impl<M, Scope, Used, Left, Other, OtherGrouped, LeftProof, OtherProof, Outer>
    MarkerAggValidFor<CompoundGroups<Left, Other, OtherGrouped>, (LeftProof, OtherProof), Outer>
    for Scoped<M, Scope, Used>
where
    Self: MarkerAggValidFor<Left, LeftProof, Outer>,
    Other: MarkerAggValidFor<OtherGrouped, OtherProof, Outer>,
{
}

/// The [`QueryCheck`] of a subquery: its selection `Marker` is valid for its
/// GROUP BY `Grouped`.
#[doc(hidden)]
pub struct SubqueryGroups<Marker, Grouped>(PhantomData<(Marker, Grouped)>);

impl<Outer, Marker, Grouped, Proof> QueryCheck<Outer, Proof> for SubqueryGroups<Marker, Grouped> where
    Marker: MarkerAggValidFor<Grouped, Proof, Outer>
{
}

/// A SELECT list `Cols` whose combined aggregate status is `Self` is valid
/// without GROUP BY.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "aggregates and plain columns are selected together without GROUP BY",
    label = "this query, or a subquery in it, mixes aggregated and ungrouped columns",
    note = "add the plain columns to `.group_by(...)`, or wrap them in an aggregate such as \
            `max(...)`"
)]
pub trait UngroupedList<Cols, Proof, Scope> {}

impl<Cols, Scope> UngroupedList<Cols, (), Scope> for AllScalar {}

// One group, by nothing.
impl<Cols, Proof, Scope> UngroupedList<Cols, Proof, Scope> for AllAgg where
    Cols: TupleList<List: ScalarColumnsIn<GroupedBy<Outside<Scope>>, Proof>>
{
}

impl<Cols, Proof, Scope> UngroupedList<Cols, Proof, Scope> for MixedAgg where
    Cols: TupleList<List: ScalarColumnsIn<GroupedBy<Outside<Scope>>, Proof>>
{
}

// =============================================================================
// HAVING, ORDER BY and DISTINCT ON
// =============================================================================

/// A HAVING, ORDER BY or DISTINCT ON that reads `Sources` has one value per
/// result row of a query that selects `Self` and is grouped by `Grouped`.
///
/// Not checked: raw SQL, erased terms, and queries grouped by an expression,
/// which the clause may use too.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this clause reads a column that is not in GROUP BY",
    label = "reads an ungrouped column",
    note = "add the column to `.group_by(...)`, or wrap it in an aggregate such as `max(...)`"
)]
pub trait ClauseGrouped<Grouped, Sources, Proof> {}

impl<Sources, Scope, Used, M: OneRow<Sources, Proof>, Proof> ClauseGrouped<(), Sources, Proof>
    for Scoped<M, Scope, Used>
{
}

impl<Sources, Scope, Used, M, Proof, ReadProof>
    ClauseGrouped<DistinctRows, Sources, (Proof, ReadProof)> for Scoped<M, Scope, Used>
where
    M: OneRow<Sources, Proof> + DistinctOutputs,
    Sources: GroupedSources<Nil, Nil, M::Outputs, ReadProof>,
{
}

/// An aggregate is not compared with the selected ones.
impl<Groups, Sources, Scope, Used, M, Proof, ReadProof>
    ClauseGrouped<DistinctGroups<Groups>, Sources, (Proof, ReadProof)> for Scoped<M, Scope, Used>
where
    Self: ClauseGrouped<Groups, Sources, Proof>,
    M: DistinctOutputs,
    Sources: GroupedSources<Nil, Nil, M::Outputs, ReadProof>,
{
}

impl<OnSources, Sources, Scope, Used, M: OneRow<Sources, Proof>, Proof>
    ClauseGrouped<DistinctOnRows<OnSources>, Sources, Proof> for Scoped<M, Scope, Used>
{
}

impl<OnSources, Groups, Sources, Scope, Used, M, Proof>
    ClauseGrouped<DistinctOnGroups<OnSources, Groups>, Sources, Proof> for Scoped<M, Scope, Used>
where
    Self: ClauseGrouped<Groups, Sources, Proof>,
{
}

impl<Tables, Columns, Sources, M, Scope, Used, Proof>
    ClauseGrouped<GroupedBy<Tables, Columns>, Sources, Proof> for Scoped<M, Scope, Used>
where
    Sources: GroupedSources<Outside<Scope>, Tables, Columns, Proof>,
{
}

impl<Tables, Columns, Head, Tail, Sources, M, Scope, Used>
    ClauseGrouped<GroupedBy<Tables, Columns, Cons<Head, Tail>>, Sources, ()>
    for Scoped<M, Scope, Used>
{
}

/// The ORDER BY of a compound query reads its outputs, not its sources.
impl<Left, Other, OtherGrouped, Sources, M, Scope, Used>
    ClauseGrouped<CompoundGroups<Left, Other, OtherGrouped>, Sources, ()>
    for Scoped<M, Scope, Used>
{
}

/// What the ORDER BY of a `SELECT DISTINCT` that selects `Self` may read.
///
/// The rows that an output row stands for can differ in any other column. The
/// check is by column: ordering by `name` is accepted when only `lower(name)`
/// is selected, although PostgreSQL and MySQL reject that.
#[doc(hidden)]
pub trait DistinctOutputs {
    /// The [`GroupedColumn`]s.
    type Outputs;
}

impl DistinctOutputs for SelectStar {
    type Outputs = AnyOutput;
}

impl DistinctOutputs for SelectExpr {
    type Outputs = AnyOutput;
}

impl<Cols: ExprSources<Sources: ColumnsRead>> DistinctOutputs for SelectCols<Cols> {
    type Outputs = Outputs<<Cols::Sources as ColumnsRead>::Columns<Nil>>;
}

impl<R: SelectTableFields<TableFields: DistinctOutputs>> DistinctOutputs for SelectAs<R> {
    type Outputs = <R::TableFields as DistinctOutputs>::Outputs;
}

/// The fields of the struct name no table column.
impl DistinctOutputs for Nil {
    type Outputs = AnyOutput;
}

impl<Head, Tail> DistinctOutputs for Cons<Head, Tail>
where
    Self: FieldColumns,
{
    type Outputs = Outputs<<Self as FieldColumns>::Columns>;
}

/// The columns that the [`TableFields`] list `Self` reads, as one list.
#[doc(hidden)]
pub trait FieldColumns {
    type Columns;
}

impl FieldColumns for Nil {
    type Columns = Nil;
}

impl<Source, Fields, Selected, Tail> FieldColumns
    for Cons<TableFields<Source, Fields, Selected>, Tail>
where
    Tail: FieldColumns,
    Selected: Concat<Tail::Columns>,
{
    type Columns = Selected::Output;
}

/// Any column: the selection has all of them, or is not known.
#[doc(hidden)]
pub struct AnyOutput;

impl<Column> GroupedColumn<Column, ScopeHere> for AnyOutput {}

/// The columns that a `SELECT DISTINCT` reads.
#[doc(hidden)]
pub struct Outputs<Columns>(PhantomData<Columns>);

impl<Columns, Column> GroupedColumn<Column, ScopeHere> for Outputs<Columns> where
    Search<False, Columns>: DistinctColumn<Column>
{
}

/// The search for a column in the columns that a `SELECT DISTINCT` selects.
/// `Found` is whether the one before `Rest` is it.
#[doc(hidden)]
pub struct Search<Found, Rest>(PhantomData<(Found, Rest)>);

/// The [`Search`] `Self` finds `Column`.
///
/// Each step is one trait, not one for the comparison and one for the rest of
/// the list, because the compiler limits how deep traits may nest.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`SELECT DISTINCT` is ordered by `{Column}`, which it does not select",
    label = "select this column too, or order by a selected one",
    note = "a row of the result can stand for rows that differ in this column"
)]
pub trait DistinctColumn<Column> {}

impl<Rest, Column> DistinctColumn<Column> for Search<True, Rest> {}

impl<Head, Tail, Column> DistinctColumn<Column> for Search<False, Cons<Head, Tail>>
where
    Column: KeyedColumn,
    Head: KeyedColumn<Key: SameColumn<Column::Key>>,
    Search<<Head::Key as SameColumn<Column::Key>>::Out, Tail>: DistinctColumn<Column>,
{
}

/// The sources `Sources` of a clause are valid for a query that selects `Self`
/// without GROUP BY. If it selects an aggregate, all rows make one group, so
/// the clause may read only aggregates; else it may read none.
#[doc(hidden)]
pub trait OneRow<Sources, Proof> {}

impl<Sources: NoAggregates> OneRow<Sources, ()> for SelectStar {}

impl<Sources> OneRow<Sources, ()> for SelectExpr {}

impl<Sources: NoAggregates, R> OneRow<Sources, ()> for SelectAs<R> {}

impl<Sources, Cols, Proof> OneRow<Sources, Proof> for SelectCols<Cols>
where
    Cols: HasAggStatus,
    Cols::Status: OneRowStatus<Sources, Proof>,
{
}

/// [`OneRow`] for a SELECT list whose aggregate status is `Self`.
#[doc(hidden)]
pub trait OneRowStatus<Sources, Proof> {}

impl<Sources: NoAggregates> OneRowStatus<Sources, ()> for AllScalar {}

impl<Sources, Proof> OneRowStatus<Sources, Proof> for AllAgg where
    Sources: GroupedSources<Nil, Nil, Nil, Proof>
{
}

impl<Sources, Proof> OneRowStatus<Sources, Proof> for MixedAgg where
    Sources: GroupedSources<Nil, Nil, Nil, Proof>
{
}
