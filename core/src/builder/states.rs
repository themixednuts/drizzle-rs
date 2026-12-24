//! Shared typestate markers for dialect query builders.

use core::marker::PhantomData;

use crate::order::{ByOutputs, ByRows};

use super::{ClauseAllowed, ExecutableState, clause};

//------------------------------------------------------------------------------
// SELECT states
//------------------------------------------------------------------------------

/// Marker for the initial state of `SelectBuilder`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectInitial;

/// Marker for the state after FROM clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectFromSet;

/// Marker for the state after JOIN clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectJoinSet;

/// Marker for the state after WHERE clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectWhereSet;

/// Marker for the state after GROUP BY clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectGroupSet;

/// Marker for the state after HAVING clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectHavingSet;

/// Marker for the state after ORDER BY clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectOrderSet;

/// Marker for the state after LIMIT clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectLimitSet;

/// Marker for the state after OFFSET clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectOffsetSet;

/// Marker for the state after set operations (UNION/INTERSECT/EXCEPT).
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectSetOpSet;

/// Marker for the state after a row-locking clause (`FOR UPDATE`,
/// `FOR SHARE`, ...).
///
/// `Tables` is [`LocksAll`] or, after `.of(...)`, [`LocksSome`]. `Wait` is
/// [`Blocks`] until `.nowait()` or `.skip_locked()` is called, then
/// [`WaitSet`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectForSet<Tables = LocksAll, Wait = Blocks>(PhantomData<(Tables, Wait)>);

/// A locking clause without `OF`: it locks rows of every table in the query.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocksAll;

/// A locking clause with `OF`: it locks rows of the tables it names.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocksSome;

/// A locking clause that waits for rows other transactions have locked.
#[derive(Debug, Clone, Copy, Default)]
pub struct Blocks;

/// A locking clause with `NOWAIT` or `SKIP LOCKED`.
#[derive(Debug, Clone, Copy, Default)]
pub struct WaitSet;

/// Implements [`ExecutableState`]: `keeps` lists the states that keep the row
/// count of the selection, `any` the states that can return any number.
macro_rules! executable {
    (keeps: $($kept:ty),+; any: $($state:ty),+ $(,)?) => {
        $(impl ExecutableState for $kept {
            type Rows<R: crate::row::RowCount> = R;
        })+
        executable!(any: $($state),+);
    };
    (any: $($state:ty),+ $(,)?) => {
        $(impl ExecutableState for $state {
            type Rows<R: crate::row::RowCount> = crate::row::ZeroOrMore;
        })+
    };
}

/// Implements [`ClauseAllowed`] for the states in which each clause may come
/// next.
macro_rules! allow {
    ($($clause:ident: $($state:ident),+;)+) => {
        $($(impl ClauseAllowed<clause::$clause> for $state {})+)+
    };
}

executable! {
    keeps: SelectFromSet, SelectJoinSet, SelectWhereSet, SelectOrderSet;
    any: SelectGroupSet, SelectHavingSet, SelectLimitSet, SelectOffsetSet, SelectSetOpSet,
}
impl<Tables, Wait> ExecutableState for SelectForSet<Tables, Wait> {
    type Rows<R: crate::row::RowCount> = crate::row::ZeroOrMore;
}

allow! {
    Join: SelectFromSet, SelectJoinSet;
    Where: SelectFromSet, SelectJoinSet;
    GroupBy: SelectFromSet, SelectJoinSet, SelectWhereSet;
    Having: SelectGroupSet;
    Limit: SelectFromSet, SelectJoinSet, SelectWhereSet, SelectGroupSet, SelectHavingSet,
        SelectOrderSet, SelectSetOpSet;
    Compound: SelectFromSet, SelectJoinSet, SelectWhereSet, SelectGroupSet, SelectHavingSet,
        SelectOrderSet, SelectLimitSet, SelectOffsetSet, SelectSetOpSet;
    Source: SelectFromSet, SelectJoinSet, SelectWhereSet, SelectGroupSet, SelectHavingSet,
        SelectOrderSet, SelectLimitSet, SelectOffsetSet, SelectSetOpSet;
    Lock: SelectFromSet, SelectJoinSet, SelectWhereSet, SelectGroupSet, SelectHavingSet,
        SelectOrderSet, SelectLimitSet, SelectOffsetSet;
}
// A locking SELECT still feeds a derived table or an INSERT, but cannot be a
// set operand.
impl<Tables, Wait> ClauseAllowed<clause::Source> for SelectForSet<Tables, Wait> {}
// Each table can be locked in its own way: `FOR UPDATE OF a FOR SHARE OF b`.
impl<Wait> ClauseAllowed<clause::Lock> for SelectForSet<LocksSome, Wait> {}

/// The states in which `.order_by()` may come next.
#[diagnostic::on_unimplemented(
    message = "builder state `{Self}` does not allow `drizzle_core::builder::clause::OrderBy`",
    label = "not available at this point of the query",
    note = "SELECT clauses go in order: FROM, JOIN, WHERE, GROUP BY, HAVING, ORDER BY, LIMIT, OFFSET"
)]
pub trait OrderAllowed {
    /// What the query can be ordered by: [`ByRows`], or [`ByOutputs`] after a
    /// set operation, whose result has no tables.
    type By;
}

impl OrderAllowed for SelectFromSet {
    type By = ByRows;
}
impl OrderAllowed for SelectJoinSet {
    type By = ByRows;
}
impl OrderAllowed for SelectWhereSet {
    type By = ByRows;
}
impl OrderAllowed for SelectGroupSet {
    type By = ByRows;
}
impl OrderAllowed for SelectHavingSet {
    type By = ByRows;
}
impl OrderAllowed for SelectSetOpSet {
    type By = ByOutputs;
}

/// The states in which `.offset()` may come next.
#[diagnostic::on_unimplemented(
    message = "builder state `{Self}` does not allow `drizzle_core::builder::clause::Offset`",
    label = "not available at this point of the query",
    note = "SELECT clauses go in order: FROM, JOIN, WHERE, GROUP BY, HAVING, ORDER BY, LIMIT, OFFSET"
)]
pub trait OffsetAllowed {
    /// Whether the query already has a LIMIT. SQLite and MySQL only take
    /// OFFSET as part of one, so without it they get a limit that no result
    /// reaches.
    const AFTER_LIMIT: bool = false;
}

impl OffsetAllowed for SelectFromSet {}
impl OffsetAllowed for SelectJoinSet {}
impl OffsetAllowed for SelectWhereSet {}
impl OffsetAllowed for SelectGroupSet {}
impl OffsetAllowed for SelectHavingSet {}
impl OffsetAllowed for SelectOrderSet {}
impl OffsetAllowed for SelectSetOpSet {}
impl OffsetAllowed for SelectLimitSet {
    const AFTER_LIMIT: bool = true;
}

/// Defines the crate-local traits `SelectState`, implemented for every state
/// of a SELECT, and `StartState`, implemented for the states before a
/// statement.
///
/// SELECT, INSERT, UPDATE and DELETE builders are one type in different
/// states, and some of their methods share a name (`r#where`, `select`).
/// Rust accepts that only if it can see that the impl blocks cover different
/// states, and it can only rule a state out with a trait of the same crate.
///
/// A crate that wraps another crate's builder names that crate's traits, which
/// its own then require: `state_traits!(in path::to::traits; ...)`.
#[doc(hidden)]
#[macro_export]
macro_rules! state_traits {
    ($(in $($wrapped:ident)::+;)? $([$($generics:ident),*] $extra:ty),* $(,)?) => {
        /// A state of a SELECT builder.
        #[doc(hidden)]
        #[diagnostic::on_unimplemented(
            message = "this method is only for a SELECT, not in state `{Self}`",
            label = "not available at this point of the query"
        )]
        pub trait SelectState $(: $($wrapped)::+::SelectState)? {}

        $crate::state_traits!(@core
            SelectInitial, SelectFromSet, SelectJoinSet, SelectWhereSet, SelectGroupSet,
            SelectHavingSet, SelectOrderSet, SelectLimitSet, SelectOffsetSet, SelectSetOpSet
        );
        impl<Tables, Wait> SelectState for $crate::builder::SelectForSet<Tables, Wait> {}
        $(impl<$($generics),*> SelectState for $extra {})*

        /// A state in which a statement can start.
        #[doc(hidden)]
        #[diagnostic::on_unimplemented(
            message = "this method starts a statement, but one has started already",
            label = "not available at this point of the query"
        )]
        pub trait StartState $(: $($wrapped)::+::StartState)? {}

        impl StartState for $crate::builder::BuilderInit {}
        impl StartState for $crate::builder::CTEInit {}
    };
    (@core $($state:ident),+) => {
        $(impl SelectState for $crate::builder::$state {})+
    };
}

//------------------------------------------------------------------------------
// INSERT states
//------------------------------------------------------------------------------

/// Marker for the initial state of `InsertBuilder`.
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertInitial;

/// Marker for the state after VALUES are set.
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertValuesSet;

/// Marker for the state after RETURNING clause is added.
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertReturningSet;

/// Marker for the state after ON CONFLICT is set.
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertOnConflictSet;

/// Marker for the state after DO UPDATE SET (before optional WHERE).
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertDoUpdateSet;

/// Marker for the state of a MySQL `INSERT IGNORE` before its rows are given.
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertIgnoreSet;

executable!(any: InsertValuesSet, InsertReturningSet, InsertOnConflictSet, InsertDoUpdateSet);

//------------------------------------------------------------------------------
// DELETE states
//------------------------------------------------------------------------------

/// Marker for the initial state of `DeleteBuilder`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteInitial;

/// Marker for the state after WHERE clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteWhereSet;

/// Marker for the state after RETURNING clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteReturningSet;

executable!(any: DeleteWhereSet, DeleteReturningSet);

//------------------------------------------------------------------------------
// UPDATE states
//------------------------------------------------------------------------------

/// Marker for the initial state of `UpdateBuilder`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateInitial;

/// Marker for the state after SET clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateSetClauseSet;

/// Marker for the state after FROM clause (PostgreSQL).
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateFromSet;

/// Marker for the state after WHERE clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateWhereSet;

/// Marker for the state after RETURNING clause.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateReturningSet;

executable!(any: UpdateWhereSet, UpdateReturningSet);
