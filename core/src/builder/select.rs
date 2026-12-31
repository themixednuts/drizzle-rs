//! What the SELECT builders of all dialects share: the traits that connect
//! them to other statements, and the macros that define their methods.
//!
//! A dialect's query builder and the driver builders of the `drizzle` crate
//! that wrap it have the same clause methods with the same type-level rules.
//! [`builder_methods!`](crate::builder_methods) writes those methods for both,
//! so a rule is stated once.

use crate::row::{DistinctGroups, DistinctRows, GroupedBy, SelectionRows, ZeroOrMore};
use crate::scope::{AnyColumn, At, NoWindows, ScopeEntry, Scoped, SelectSources};
use crate::traits::SQLParam;
use crate::{MySQLDialect, PostgresDialect, SQL, SQLTableInfo, Token};

/// A complete SELECT that other statements can read rows from: an operand of
/// `UNION`, `INTERSECT` and `EXCEPT`, or the source of `INSERT ... SELECT`.
///
/// `Row` is the row type the query returns.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this query does not select the columns needed here",
    label = "it is not a complete SELECT of matching columns",
    note = "a set operand (UNION, INTERSECT, EXCEPT) and an INSERT ... SELECT source select the same number of columns, of matching types, in the same order",
    note = "an INSERT, UPDATE or DELETE cannot be used here, even with RETURNING"
)]
pub trait IntoSelectQuery<'a, V: SQLParam, Schema, Row> {
    /// The query's builder state.
    type State;
    /// The query's select marker.
    type Marker;
    /// The query's GROUP BY columns.
    type Grouped;

    /// Returns the query's SQL.
    fn into_select_sql(self) -> SQL<'a, V>;
}

/// The tables whose rows a locking clause locks: one table of the query, or a
/// tuple of them.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a table a locking clause can name",
    label = "`.of(...)` takes a table of this query, or a tuple of them"
)]
pub trait LockTables {
    /// The sources that must be in the query's scope.
    type Sources;

    /// Renders the names the query knows the tables by.
    fn lock_names<'a, V: SQLParam>(&self) -> SQL<'a, V>;
}

impl<Table: SQLTableInfo + ScopeEntry> LockTables for Table {
    type Sources = AnyColumn<Table>;

    fn lock_names<'a, V: SQLParam>(&self) -> SQL<'a, V> {
        SQL::ident(self.name())
    }
}

macro_rules! impl_lock_tables {
    ($first:ident $(, $table:ident)*) => {
        #[allow(non_snake_case)]
        impl<$first: LockTables, $($table: LockTables),*> LockTables for ($first, $($table,)*) {
            type Sources = impl_lock_tables!(@sources $first $(, $table)*);

            fn lock_names<'a, V: SQLParam>(&self) -> SQL<'a, V> {
                let ($first, $($table,)*) = self;
                #[allow(unused_mut)]
                let mut names = $first.lock_names();
                $(
                    names.push_mut(Token::COMMA);
                    names.append_mut($table.lock_names());
                )*
                names
            }
        }
    };
    (@sources $first:ident) => { $first::Sources };
    (@sources $first:ident, $($rest:ident),+) => {
        ($first::Sources, impl_lock_tables!(@sources $($rest),+))
    };
}

impl_lock_tables!(A);
impl_lock_tables!(A, B);
impl_lock_tables!(A, B, C);
impl_lock_tables!(A, B, C, D);
impl_lock_tables!(A, B, C, D, E);
impl_lock_tables!(A, B, C, D, E, F);
impl_lock_tables!(A, B, C, D, E, F, G);
impl_lock_tables!(A, B, C, D, E, F, G, H);

/// Whether a dialect can lock the rows behind a query that selects `Marker`
/// and has the grouping `Self`.
///
/// No dialect locks the rows of a compound query. `PostgreSQL` needs each
/// result row to come from one row of each table; `MySQL` locks every row it
/// reads.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this query cannot lock rows",
    label = "a locking clause is not allowed here",
    note = "PostgreSQL cannot lock rows with GROUP BY, DISTINCT or aggregates, and no database \
            can with UNION, INTERSECT or EXCEPT",
    note = "lock the rows in a query of their own, or in a derived table"
)]
pub trait LockableRows<Dialect, Marker> {}

impl<M, Scope, Used> LockableRows<PostgresDialect, Scoped<M, Scope, Used>> for ()
where
    Scoped<M, Scope, Used>: SelectionRows<Rows: RowPerTableRow>,
    M: SelectSources<Sources: NoWindows>,
    Used: ClausesWithoutWindows,
{
}

/// The clauses recorded in `Self`, the `Used` of a [`Scoped`] marker, have no
/// window function.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a query that sorts by a window function cannot lock rows",
    label = "PostgreSQL does not allow a locking clause here",
    note = "lock the rows in a query of their own, or in a derived table"
)]
pub trait ClausesWithoutWindows {}

impl ClausesWithoutWindows for () {}

impl<Check> ClausesWithoutWindows for crate::scope::Checked<Check> {}

impl<Scope, S: NoWindows> ClausesWithoutWindows for At<Scope, S> {}

// A clause after the others, or a joined derived table's own clauses.
impl<A: ClausesWithoutWindows, B: ClausesWithoutWindows> ClausesWithoutWindows for (A, B) {}

/// The row count of a selection that gives a row for each row it reads: not
/// one of only aggregates.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a query that selects only aggregates cannot lock rows",
    label = "PostgreSQL does not allow a locking clause here",
    note = "lock the rows in a derived table, and aggregate over it"
)]
pub trait RowPerTableRow {}

impl RowPerTableRow for ZeroOrMore {}

impl<Marker> LockableRows<MySQLDialect, Marker> for () {}

impl<Marker> LockableRows<MySQLDialect, Marker> for DistinctRows {}

impl<Groups, Marker> LockableRows<MySQLDialect, Marker> for DistinctGroups<Groups> {}

impl<Tables, Columns, Exprs, Marker> LockableRows<MySQLDialect, Marker>
    for GroupedBy<Tables, Columns, Exprs>
{
}

/// Defines methods of a query builder.
///
/// ```text
/// builder_methods! {
///     (Builder mode [generics] 'a Value<'a>; SchemaType)
///     /// Docs added after the method's own summary.
///     r#where;
///     limit;
/// }
/// ```
///
/// `Builder` is a type alias with the parameters
/// `<generics, Schema, State, Table, Marker, Row, Grouped>`. With mode
/// `query` it is a dialect's query builder: the methods render SQL. With mode
/// `attached` it is a driver's builder around one: the methods call the
/// method of the same name on the query builder, through `map`.
///
/// The caller must have the crate-local traits `SelectState` and `StartState`
/// in scope (see
/// [`state_traits!`](crate::state_traits)).
#[doc(hidden)]
#[macro_export]
macro_rules! builder_methods {
    ($context:tt $($(#[$doc:meta])* $method:ident;)+) => {
        $($crate::builder_method! { $method $context $(#[$doc])* })+
    };
}

/// The body of a [`builder_methods!`] method: the SQL it renders, or a call to
/// the wrapped builder's method.
#[doc(hidden)]
#[macro_export]
macro_rules! method_body {
    (query $Builder:ident, $self:ident.$method:ident($($arg:expr),*), $sql:expr) => {
        $Builder::from_sql($sql)
    };
    (attached $Builder:ident, $self:ident.$method:ident($($arg:expr),*), $sql:expr) => {
        $self.map(|builder| builder.$method($($arg),*))
    };
}

/// One method of [`builder_methods!`].
#[doc(hidden)]
#[macro_export]
macro_rules! builder_method {
    (from ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, M, G> $B<$($g)*, S, $crate::builder::SelectInitial, (), M, (), G> {
            /// Sets the FROM source: a table, a CTE, or a derived table made
            /// with [`alias`](Self::alias).
            ///
            /// The result row type is inferred from the selected columns and
            /// this source. With `select(())`, the row is the source's whole
            /// select model.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn from<T>(
                self,
                source: T,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectFromSet,
                T,
                $crate::FromMarker<M, T>,
                <M as $crate::ResolveRow<T>>::Row,
                G,
            >
            where
                T: $crate::ToSQL<$a, $V> + $crate::ScopeEntry,
                M: $crate::ResolveRow<T>,
            {
                $crate::method_body!($mode $B, self.from(source), $crate::helpers::from(self.sql, source))
            }
        }
    };
    (r#where ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: SelectState + $crate::ClauseAllowed<$crate::clause::Where>,
        {
            /// Adds a WHERE clause, which keeps the rows the condition is true
            /// for.
            ///
            /// The condition must be a boolean expression. Combine conditions
            /// with `and` and `or`.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn r#where<E>(
                self,
                condition: E,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectWhereSet,
                T,
                <M as $crate::HasScope>::With<E::Sources>,
                R,
                G,
            >
            where
                M: $crate::HasScope,
                E: $crate::expr::Expr<$a, $V>,
                E::SQLType: $crate::types::BooleanLike,
                E::Sources: $crate::scope::RowSources,
            {
                $crate::method_body!($mode $B, self.r#where(condition), $crate::helpers::r#where(self.sql, condition))
            }
        }
    };
    (group_by ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::GroupBy>,
        {
            /// Adds a GROUP BY clause. Pass one expression or a tuple.
            ///
            /// A grouped query returns one row per group, so everything it
            /// selects must have one value per group. That holds for an
            /// aggregate, a constant, a grouped expression, and any expression
            /// whose columns are all grouped. Grouping by a table's
            /// single-column primary key determines the whole row, so it
            /// covers every column of that table.
            ///
            /// The query is checked when it is prepared or run. An expression
            /// over grouped columns must be listed itself when `GROUP BY` also
            /// has a computed expression.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn group_by<Gr>(
                self,
                columns: Gr,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectGroupSet,
                T,
                <M as $crate::HasScope>::With<Gr::Sources>,
                R,
                G::GroupBy<Gr::Grouped>,
            >
            where
                M: $crate::HasScope,
                G: $crate::row::GroupingRows,
                Gr: $crate::IntoGroupBy<$a, $V>,
                Gr::Sources: $crate::scope::RowSources,
            {
                $crate::method_body!($mode $B, self.group_by(columns), $crate::helpers::group_by(self.sql, columns))
            }
        }
    };
    (having ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Having>,
        {
            /// Adds a HAVING clause, which keeps the groups the condition is
            /// true for.
            ///
            /// Only available after [`group_by`](Self::group_by), and once.
            /// The condition must be a boolean expression. Outside of
            /// aggregates, it can only read grouped columns.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn having<E, GroupProof>(
                self,
                condition: E,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectHavingSet,
                T,
                <M as $crate::HasScope>::With<E::Sources>,
                R,
                G,
            >
            where
                M: $crate::HasScope + $crate::row::ClauseGrouped<G::Having, E::Sources, GroupProof>,
                G: $crate::row::GroupingRows,
                E: $crate::expr::Expr<$a, $V>,
                E::SQLType: $crate::types::BooleanLike,
                E::Sources: $crate::scope::NoWindows,
            {
                $crate::method_body!($mode $B, self.having(condition), $crate::helpers::having(self.sql, condition))
            }
        }
    };
    (order_by ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: SelectState + $crate::builder::OrderAllowed,
        {
            /// Adds an ORDER BY clause.
            ///
            /// Pass a column (ascending by default), `asc(..)` or `desc(..)`,
            /// or a tuple of them.
            ///
            /// With GROUP BY, sort by grouped columns and aggregates.
            ///
            /// After a set operation (`union`, `intersect`, `except`) the
            /// clause sorts the combined result, so it can only use output
            /// columns: columns the first query selects, or
            /// [`output_alias`](drizzle_core::output_alias) for an output with
            /// an alias.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn order_by<O, Proof, GroupProof>(
                self,
                order: O,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectOrderSet,
                T,
                <M as $crate::HasScope>::With<O::Sources>,
                R,
                G,
            >
            where
                M: $crate::HasScope + $crate::row::ClauseGrouped<G, O::Sources, GroupProof>,
                O: $crate::order::OrderTerms<$a, $V, State::By, M, Proof>,
            {
                $crate::method_body!($mode $B, self.order_by(order), $crate::helpers::order_by(self.sql, order.into_order_sql()))
            }
        }
    };
    (limit ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: SelectState + $crate::ClauseAllowed<$crate::clause::Limit>,
        {
            /// Adds a LIMIT clause: the query returns at most `limit` rows.
            ///
            /// Pass an integer or an integer placeholder.
            $(#[$doc])*
            #[inline]
            #[must_use]
            pub fn limit<P>(
                self,
                limit: P,
            ) -> $B<$($g)*, S, $crate::builder::SelectLimitSet, T, M, R, G>
            where
                P: $crate::PaginationArg<$a, $V>,
            {
                $crate::method_body!($mode $B, self.limit(limit), $crate::helpers::limit(self.sql, limit))
            }
        }
    };
    (offset ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::builder::OffsetAllowed,
        {
            /// Skips the first `offset` rows. Works with or without a
            /// [`limit`](Self::limit) before it.
            $(#[$doc])*
            #[inline]
            #[must_use]
            pub fn offset<P>(
                self,
                offset: P,
            ) -> $B<$($g)*, S, $crate::builder::SelectOffsetSet, T, M, R, G>
            where
                P: $crate::PaginationArg<$a, $V>,
            {
                $crate::method_body!($mode $B, self.offset(offset), $crate::helpers::offset::<$V, State, P>(self.sql, offset))
            }
        }
    };
    (joins ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Join>,
        {
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; join, $crate::Join::new(), InnerJoin,
                /// Adds a `JOIN` (an inner join).
                ///
                /// The argument says what to join and how rows match:
                ///
                /// - `(source, condition)`: an ON condition. It may read the
                ///   tables already in the query and the joined one; this is
                ///   checked when the query is prepared or run.
                /// - `table`: the one foreign key between the table and the
                ///   last joined table, in either direction.
                /// - `(source, using(columns))`: columns of the same name on
                ///   both sides, given as columns of `source`.
                /// - `natural(source)`: every column name both sides share.
                ///
                /// A source is a table, a view, a CTE, or a derived table (see
                /// [`alias`](Self::alias)).
                ///
                /// The other join methods take the same argument. After a
                /// LEFT, RIGHT or FULL join, selected columns of the side that
                /// may be missing decode as `Option`; with `select(())`, that
                /// side's whole model is an `Option` in the row.
                $(#[$doc])*
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; inner_join, $crate::Join::new().inner(), InnerJoin,
                /// Adds an `INNER JOIN`. See [`join`](Self::join).
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; left_join, $crate::Join::new().left(), LeftJoin,
                /// Adds a `LEFT JOIN`, which keeps rows that have no match in
                /// the joined source. See [`join`](Self::join).
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; left_outer_join, $crate::Join::new().left().outer(), LeftJoin,
                /// Adds a `LEFT OUTER JOIN`, the same as
                /// [`left_join`](Self::left_join).
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; right_join, $crate::Join::new().right(), RightJoin,
                /// Adds a `RIGHT JOIN`, which keeps rows of the joined source
                /// that have no match in the query so far. See
                /// [`join`](Self::join).
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; right_outer_join, $crate::Join::new().right().outer(), RightJoin,
                /// Adds a `RIGHT OUTER JOIN`, the same as
                /// [`right_join`](Self::right_join).
            }

            /// Adds a `CROSS JOIN`, which pairs every row with every row of
            /// `source`.
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn cross_join<J>(
                self,
                source: J,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectJoinSet,
                J::JoinedTable,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::InnerJoin>>::Marker,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::InnerJoin>>::Row,
                G,
            >
            where
                J: $crate::JoinSource<$a, $V>,
                M: $crate::JoinStep<R, J::JoinedTable, $crate::InnerJoin>,
            {
                $crate::method_body!($mode $B, self.cross_join(source), self.sql.append(&$crate::Join::new().cross()).append(source.into_join_source_sql()))
            }
        }
    };
    // MySQL has no FULL JOIN.
    (full_joins ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Join>,
        {
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; full_join, $crate::Join::new().full(), FullJoin,
                /// Adds a `FULL JOIN`, which keeps rows without a match from
                /// both sides. See [`join`](Self::join).
                $(#[$doc])*
            }
            $crate::select_join! {
                $B $mode [$($g)*] $a $V; full_outer_join, $crate::Join::new().full().outer(), FullJoin,
                /// Adds a `FULL OUTER JOIN`, the same as
                /// [`full_join`](Self::full_join).
            }
        }
    };
    (lateral_joins ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Join>,
        {
            /// Adds `INNER JOIN LATERAL (subquery) AS name ON condition`.
            ///
            /// Pass `(derived table, condition)`. A lateral subquery may read
            /// columns of the tables joined before it.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn inner_join_lateral<J>(
                self,
                arg: J,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectJoinSet,
                J::JoinedTable,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>, J::OnSources>>::Marker,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>, J::OnSources>>::Row,
                G,
            >
            where
                J: $crate::LateralArg<$a, $V>,
                M: $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>, J::OnSources>,
                J::OnSources: $crate::scope::RowSources,
            {
                $crate::method_body!($mode $B, self.inner_join_lateral(arg), self.sql.append(arg.into_lateral_sql($crate::Join::new().inner())))
            }

            /// Adds `LEFT JOIN LATERAL (subquery) AS name ON condition`.
            ///
            /// Like [`inner_join_lateral`](Self::inner_join_lateral), but
            /// keeps rows with no match: the columns of the subquery are then
            /// NULL, so they decode as `Option`.
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn left_join_lateral<J>(
                self,
                arg: J,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectJoinSet,
                J::JoinedTable,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::LeftJoin>, J::OnSources>>::Marker,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::LeftJoin>, J::OnSources>>::Row,
                G,
            >
            where
                J: $crate::LateralArg<$a, $V>,
                M: $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::LeftJoin>, J::OnSources>,
                J::OnSources: $crate::scope::RowSources,
            {
                $crate::method_body!($mode $B, self.left_join_lateral(arg), self.sql.append(arg.into_lateral_sql($crate::Join::new().left())))
            }

            /// Adds `CROSS JOIN LATERAL (subquery) AS name`, with no ON
            /// condition. See [`inner_join_lateral`](Self::inner_join_lateral).
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn cross_join_lateral<J>(
                self,
                source: J,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectJoinSet,
                J::JoinedTable,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>>>::Marker,
                <M as $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>>>::Row,
                G,
            >
            where
                J: $crate::LateralSource<$a, $V>,
                M: $crate::JoinStep<R, J::JoinedTable, $crate::Lateral<$crate::InnerJoin>>,
            {
                $crate::method_body!($mode $B, self.cross_join_lateral(source), self.sql.append(source.into_cross_lateral_sql()))
            }
        }
    };
    (set_operations ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Compound>,
        {
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; union, AddsRows,
                /// Combines this query with `other` using `UNION`, which drops
                /// duplicate rows.
                ///
                /// Both queries must select the same row type, and a column that
                /// an outer join can leave NULL in `other` must be nullable in
                /// this query too. An operand with
                /// its own ORDER BY or LIMIT is grouped, so those clauses stay
                /// with it, and a chain applies left to right. After a set
                /// operation you can chain more, then `order_by`, `limit` and
                /// `offset` for the combined result.
                $(#[$doc])*
            }
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; union_all, AddsRows,
                /// Combines this query with `other` using `UNION ALL`, which
                /// keeps duplicate rows. See [`union`](Self::union).
            }
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; intersect, FiltersRows,
                /// Keeps the rows `other` also returns, without duplicates
                /// (`INTERSECT`). See [`union`](Self::union).
            }
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; except, FiltersRows,
                /// Keeps the rows `other` does not return, without duplicates
                /// (`EXCEPT`). See [`union`](Self::union).
            }
        }
    };
    // SQLite has no INTERSECT ALL or EXCEPT ALL.
    (all_set_operations ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Compound>,
        {
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; intersect_all, FiltersRows,
                /// Keeps the rows `other` also returns, counting duplicates
                /// (`INTERSECT ALL`). See [`union`](Self::union).
                $(#[$doc])*
            }
            $crate::select_set_operation! {
                $B $mode [$($g)*] $a $V; except_all, FiltersRows,
                /// Keeps the rows `other` does not return, counting duplicates
                /// (`EXCEPT ALL`). See [`union`](Self::union).
            }
        }
    };
    (locks ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Lock>,
        {
            $crate::select_lock! {
                $B $mode [$($g)*] $V; for_update, [FOR, UPDATE],
                /// Adds `FOR UPDATE`, which locks the selected rows until the
                /// transaction ends.
                ///
                /// Follow it with [`of`](Self::of) to lock rows of some of the
                /// tables only, and with [`nowait`](Self::nowait) or
                /// [`skip_locked`](Self::skip_locked) to not wait for rows
                /// that are already locked. After `of`, another locking clause
                /// can lock other tables.
                ///
                /// PostgreSQL cannot lock the rows of a query with DISTINCT,
                /// GROUP BY, a window function or only aggregates, so this
                /// does not compile there.
                $(#[$doc])*
            }
            $crate::select_lock! {
                $B $mode [$($g)*] $V; for_share, [FOR, SHARE],
                /// Adds `FOR SHARE`: until this transaction ends, others can
                /// read the selected rows but not change them. See
                /// [`for_update`](Self::for_update).
            }
        }

        impl<$($g)*, S, T, M, R, G>
            $B<$($g)*, S, $crate::builder::SelectForSet, T, M, R, G>
        {
            /// Adds `OF tables`: the locking clause locks rows of these tables
            /// only.
            ///
            /// Pass one table of the query, or a tuple of them.
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn of<Tables>(
                self,
                tables: Tables,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectForSet<$crate::builder::LocksSome>,
                T,
                <M as $crate::HasScope>::With<Tables::Sources>,
                R,
                G,
            >
            where
                M: $crate::HasScope,
                Tables: $crate::builder::LockTables,
            {
                $crate::method_body!($mode $B, self.of(tables), self.sql.push($crate::Token::OF).append(tables.lock_names()))
            }
        }

        impl<$($g)*, S, Tables, T, M, R, G>
            $B<$($g)*, S, $crate::builder::SelectForSet<Tables>, T, M, R, G>
        {
            /// Adds `NOWAIT`: the query fails at once when another transaction
            /// has locked a row, instead of waiting for it.
            #[inline]
            #[must_use]
            #[allow(clippy::type_complexity)]
            pub fn nowait(
                self,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectForSet<Tables, $crate::builder::WaitSet>,
                T,
                M,
                R,
                G,
            > {
                $crate::method_body!($mode $B, self.nowait(), self.sql.push($crate::Token::NOWAIT))
            }

            /// Adds `SKIP LOCKED`: the query leaves out rows another
            /// transaction has locked, instead of waiting for them.
            #[inline]
            #[must_use]
            #[allow(clippy::type_complexity)]
            pub fn skip_locked(
                self,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::SelectForSet<Tables, $crate::builder::WaitSet>,
                T,
                M,
                R,
                G,
            > {
                $crate::method_body!($mode $B, self.skip_locked(), self.sql.push($crate::Token::SKIP).push($crate::Token::LOCKED))
            }
        }
    };
    // Only PostgreSQL has the key lock strengths.
    (key_locks ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Lock>,
        {
            $crate::select_lock! {
                $B $mode [$($g)*] $V; for_no_key_update, [FOR, NO, KEY, UPDATE],
                /// Adds `FOR NO KEY UPDATE`: like
                /// [`for_update`](Self::for_update), but other transactions
                /// can still take `FOR KEY SHARE` locks, which foreign key
                /// checks use.
                $(#[$doc])*
            }
            $crate::select_lock! {
                $B $mode [$($g)*] $V; for_key_share, [FOR, KEY, SHARE],
                /// Adds `FOR KEY SHARE`: other transactions cannot delete the
                /// selected rows or change their key columns. See
                /// [`for_update`](Self::for_update).
            }
        }
    };
    (alias ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Source>,
        {
            /// Names this query so it can be used as a derived table,
            /// `(SELECT ...) AS name`, in `from` or a join.
            ///
            /// `name` is a value of a [`Tag`](drizzle_core::Tag) type; its
            /// `NAME` becomes the SQL alias. The result has the selected
            /// columns as typed [`fields`](drizzle_core::Derived::fields).
            ///
            /// # Panics
            ///
            /// Panics when two selected columns have the same output name.
            /// Name one with
            /// [`named`](drizzle_core::expr::AliasExt::named).
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn alias<Name, AggProof, OutputProof>(
                self,
                name: Name,
            ) -> $crate::Derived<
                $a,
                $V,
                Name,
                <M as $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>>::Projection,
                $crate::select_query_type!($mode [$($g)*] $a, S, State, T, M, R, G),
            >
            where
                Name: $crate::Tag,
                M: $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>
                    + $crate::MarkerAggValidFor<G, AggProof>,
                <M as $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>>::Projection:
                    $crate::DerivedProjection<Name>,
            {
                $crate::select_named_source!($mode self.alias(name), {
                    let _ = name;
                    // SAFETY: The state, aggregate and projection bounds above
                    // prove that this query returns the projection's columns;
                    // its scope travels in `Self`'s sources and is checked
                    // where the derived table is used.
                    unsafe { $crate::Derived::new_unchecked(self) }
                })
            }

            /// Makes this query a common table expression, `WITH name AS
            /// (SELECT ...)`.
            ///
            /// `name` is a value of a [`Tag`](drizzle_core::Tag) type; its
            /// `NAME` becomes the SQL name. Pass the result to `with` to
            /// define it, then use a reference to it in `from` or a join.
            ///
            /// The selected columns are its typed
            /// [`fields`](drizzle_core::cte::CTEView::fields), which it also
            /// derefs to: `cte.name` after `select(())`, or `cte.0` (or
            /// `let (id, name) = cte.fields();`) after a tuple of columns.
            ///
            /// # Panics
            ///
            /// Panics when two selected columns have the same output name.
            /// Name one with
            /// [`named`](drizzle_core::expr::AliasExt::named).
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn into_cte<Name, ScopeProof, AggProof, OutputProof>(
                self,
                name: Name,
            ) -> $crate::cte::CTEView<
                $a,
                $V,
                Name,
                <M as $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>>::Projection,
                $crate::select_query_type!($mode [$($g)*] $a, S, State, T, M, R, G),
            >
            where
                Name: $crate::Tag,
                M: $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>
                    + $crate::MarkerScopeValidFor<ScopeProof>
                    + $crate::MarkerAggValidFor<G, AggProof>,
                <M as $crate::DerivedSelection<$a, $V, $SchemaType, T, OutputProof>>::Projection:
                    $crate::DerivedProjection<Name>,
            {
                $crate::select_named_source!($mode self.into_cte(name), {
                    let _ = name;
                    // SAFETY: The state, scope, aggregate and projection
                    // bounds above prove that this query is complete and
                    // returns the projection's columns.
                    unsafe { $crate::cte::CTEView::new_unchecked(self) }
                })
            }
        }
    };
    ($method:ident $context:tt $(#[$doc:meta])*) => {
        $crate::change_method! { $method $context $(#[$doc])* }
    };
}

/// The query type inside a derived table or CTE: the query builder itself,
/// without a driver.
#[doc(hidden)]
#[macro_export]
macro_rules! select_query_type {
    (query [$($g:tt)*] $a:lifetime, $($param:ident),+) => { Self };
    (attached [$($g:tt)*] $a:lifetime, $($param:ident),+) => { SelectBuilder<$a, $($param),+> };
}

/// The body of `alias` and `into_cte`.
#[doc(hidden)]
#[macro_export]
macro_rules! select_named_source {
    (query $self:ident.$method:ident($name:ident), $body:block) => {
        $body
    };
    (attached $self:ident.$method:ident($name:ident), $body:block) => {
        $self.builder.$method($name)
    };
}

/// One join method of [`builder_methods!`].
#[doc(hidden)]
#[macro_export]
macro_rules! select_join {
    ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $name:ident, $join:expr, $kind:ident, $(#[$doc:meta])*) => {
        $(#[$doc])*
        #[inline]
        #[allow(clippy::type_complexity)]
        pub fn $name<J, Via>(
            self,
            arg: J,
        ) -> $B<
            $($g)*,
            S,
            $crate::builder::SelectJoinSet,
            J::JoinedTable,
            <M as $crate::JoinStep<R, J::JoinedTable, $crate::$kind, J::OnSources>>::Marker,
            <M as $crate::JoinStep<R, J::JoinedTable, $crate::$kind, J::OnSources>>::Row,
            G,
        >
        where
            J: $crate::JoinArg<$a, $V, T, Via>,
            M: $crate::JoinStep<R, J::JoinedTable, $crate::$kind, J::OnSources>,
            J::OnSources: $crate::scope::RowSources,
        {
            $crate::method_body!($mode $B, self.$name(arg), self.sql.append(arg.into_join_sql($join)))
        }
    };
}

/// One set-operation method of [`builder_methods!`]. It is named like the
/// function of [`helpers`](crate::helpers) that renders it.
#[doc(hidden)]
#[macro_export]
macro_rules! select_set_operation {
    ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $name:ident, $kind:ident, $(#[$doc:meta])*) => {
        $(#[$doc])*
        #[inline]
        #[allow(clippy::type_complexity)]
        pub fn $name<O>(
            self,
            other: O,
        ) -> $B<
            $($g)*,
            S,
            $crate::builder::SelectSetOpSet,
            T,
            <M as $crate::SetOperand<O::Marker, $crate::scope::$kind>>::Combined,
            R,
            $crate::row::CompoundGroups<G, O::Marker, O::Grouped>,
        >
        where
            O: $crate::builder::IntoSelectQuery<$a, $V, S, R>,
            O::State: $crate::ClauseAllowed<$crate::clause::Compound>,
            M: $crate::SetOperand<O::Marker, $crate::scope::$kind>,
        {
            $crate::method_body!($mode $B, self.$name(other), $crate::helpers::$name(self.sql, other.into_select_sql()))
        }
    };
}

/// One locking method of [`builder_methods!`].
#[doc(hidden)]
#[macro_export]
macro_rules! select_lock {
    ($B:ident $mode:ident [$($g:tt)*] $V:ty; $name:ident, [$($token:ident),+], $(#[$doc:meta])*) => {
        $(#[$doc])*
        #[inline]
        #[must_use]
        #[allow(clippy::type_complexity)]
        pub fn $name(self) -> $B<$($g)*, S, $crate::builder::SelectForSet, T, M, R, G>
        where
            G: $crate::builder::LockableRows<<$V as $crate::SQLParam>::DialectMarker, M>,
        {
            $crate::method_body!($mode $B, self.$name(), self.sql$(.push($crate::Token::$token))+)
        }
    };
}

/// Implements the traits that let a dialect's finished SELECT be used inside
/// another query: as a subquery expression, a set operand and an INSERT
/// source.
#[doc(hidden)]
#[macro_export]
macro_rules! select_query_traits {
    ($Builder:ident, $Value:ident) => {
        impl<'a, S, State, T, M, R, G> $crate::builder::IntoSelectQuery<'a, $Value<'a>, S, R>
            for $Builder<'a, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Source>,
        {
            type State = State;
            type Marker = M;
            type Grouped = G;

            fn into_select_sql(self) -> $crate::SQL<'a, $Value<'a>> {
                self.sql
            }
        }

        impl<'a, S, State, T, M, R, G> $crate::expr::Expr<'a, $Value<'a>>
            for $Builder<'a, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Source>,
            Self: $crate::ToSQL<'a, $Value<'a>>,
            M: $crate::expr::SubqueryType<'a, $Value<'a>> + $crate::SelectSources,
        {
            type SQLType = <M as $crate::expr::SubqueryType<'a, $Value<'a>>>::SQLType;
            type Nullable = $crate::expr::Null;
            type Aggregate = $crate::expr::Scalar;
        }

        /// A scalar subquery selected as a column decodes as an `Option`: it
        /// is NULL when the subquery returns no row.
        impl<'a, S, State, T, M, R, G> $crate::ExprValueType
            for $Builder<'a, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Source>,
            M: $crate::expr::SubqueryType<'a, $Value<'a>> + $crate::SelectSources,
            <M as $crate::expr::SubqueryType<'a, $Value<'a>>>::SQLType:
                $crate::SQLTypeToRust<<$Value<'a> as $crate::SQLParam>::DialectMarker>,
        {
            type ValueType = Option<
                <<M as $crate::expr::SubqueryType<'a, $Value<'a>>>::SQLType as $crate::SQLTypeToRust<
                    <$Value<'a> as $crate::SQLParam>::DialectMarker,
                >>::RustType,
            >;
            type OrNull = Self::ValueType;
        }

        impl<S, State, T, M, R, G> $crate::expr::SelectQuery
            for $Builder<'_, S, State, T, M, R, G>
        where
            State: $crate::ClauseAllowed<$crate::clause::Source>,
        {
        }

        impl<S, State, T, M, R, G> $crate::expr::ExprSources
            for $Builder<'_, S, State, T, M, R, G>
        where
            M: $crate::SelectSources,
        {
            type Sources = (M::Sources, $crate::scope::Checked<$crate::row::SubqueryGroups<M::Selection, G>>);
        }

        /// A subquery has one value for each row of the query around it.
        impl<S, State, T, M, R, G> $crate::expr::HasAggStatus
            for $Builder<'_, S, State, T, M, R, G>
        {
            type Status = $crate::expr::AllScalar;
        }
    };
}
