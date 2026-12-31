//! What the INSERT, UPDATE and DELETE builders of all dialects share, and the
//! methods that start a statement. See [`builder_methods!`](crate::builder_methods).

use super::{
    DeleteReturningSet, DeleteWhereSet, InsertDoUpdateSet, InsertOnConflictSet, InsertReturningSet,
    InsertValuesSet, UpdateReturningSet, UpdateWhereSet,
};

/// The states in which `.returning()` may come next.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "builder state `{Self}` does not allow `.returning()`",
    label = "not available at this point of the query",
    note = "RETURNING comes last, after the rows of an INSERT or the WHERE of an UPDATE or DELETE"
)]
pub trait ReturningAllowed {
    /// The state after it.
    type Returning;
}

impl ReturningAllowed for InsertValuesSet {
    type Returning = InsertReturningSet;
}
impl ReturningAllowed for InsertOnConflictSet {
    type Returning = InsertReturningSet;
}
impl ReturningAllowed for InsertDoUpdateSet {
    type Returning = InsertReturningSet;
}
impl ReturningAllowed for UpdateWhereSet {
    type Returning = UpdateReturningSet;
}
impl ReturningAllowed for DeleteWhereSet {
    type Returning = DeleteReturningSet;
}

/// The methods of [`builder_methods!`](crate::builder_methods) that start or
/// belong to a statement other than SELECT.
#[doc(hidden)]
#[macro_export]
macro_rules! change_method {
    (start ($B:ident query [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        $crate::start_methods!($B query [$($g)*] $a $V; $SchemaType; [&self] self; $(#[$doc])*);
    };
    (start ($B:ident attached [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        $crate::start_methods!($B attached [$($g)*] $a $V; $SchemaType; [self] self; $(#[$doc])*);
    };
    // MySQL has no INSERT after WITH: there the WITH is part of the SELECT the
    // rows come from.
    (start_insert ($B:ident query [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State: StartState> $B<$($g)*, S, State> {
            $crate::start_change!($B query $a $V; $SchemaType; [&self] self; [$($g)*] insert InsertInitial
                #[doc = "Starts an `INSERT INTO table`. Continue with `values` or `select`."]
                $(#[$doc])*);
        }
    };
    (start_insert ($B:ident attached [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State: StartState> $B<$($g)*, S, State> {
            $crate::start_change!($B attached $a $V; $SchemaType; [self] self; [$($g)*] insert InsertInitial
                #[doc = "Starts an `INSERT INTO table`. Continue with `values` or `select`."]
                $(#[$doc])*);
        }
    };
    (comments ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ExecutableState,
        {
            /// Puts a [sqlcommenter](https://google.github.io/sqlcommenter/)
            /// comment (`/*...*/`) before the statement.
            ///
            /// `/*` and `*/` inside `text` are broken up, so the text cannot
            /// end the comment early. An empty `text` adds nothing.
            $(#[$doc])*
            #[must_use]
            pub fn comment(self, text: impl AsRef<str>) -> Self {
                $crate::method_body!($mode $B, self.comment(text), $crate::sql::comment(text).append(self.sql))
            }

            /// Puts a [sqlcommenter](https://google.github.io/sqlcommenter/)
            /// comment of `key='value'` pairs before the statement.
            ///
            /// Pairs are URL-encoded, sorted by key and joined with `,`. Pairs
            /// with an empty value are skipped; if none remain, nothing is
            /// added.
            #[must_use]
            pub fn comment_tags<I, K, Val>(self, pairs: I) -> Self
            where
                I: IntoIterator<Item = (K, Val)>,
                K: AsRef<str>,
                Val: AsRef<str>,
            {
                $crate::method_body!($mode $B, self.comment_tags(pairs), $crate::sql::comment_tags(pairs).append(self.sql))
            }
        }
    };
    (prepare ($B:ident query [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M, R, G> $B<$($g)*, S, State, T, M, R, G>
        where
            State: $crate::ExecutableState,
        {
            /// Renders this query as a
            /// [`PreparedStatement`]($crate::prepared::PreparedStatement),
            /// which binds the query's placeholders by name.
            ///
            /// Only compiles when every column reference is in scope (its
            /// table is in FROM or a JOIN) and every selected column is
            /// grouped or inside an aggregate.
            $(#[$doc])*
            #[must_use]
            pub fn prepare<ScopeProof, AggProof>(
                &self,
            ) -> $crate::prepared::PreparedStatement<$a, $V>
            where
                M: $crate::MarkerScopeValidFor<ScopeProof>
                    + $crate::MarkerAggValidFor<G, AggProof>,
            {
                $crate::prepared::prepare_render(&self.sql)
            }
        }
    };
    (insert_rows $context:tt $(#[$doc:meta])*) => {
        $crate::insert_rows_methods!(InsertInitial $context $(#[$doc])*);
    };
    // The rows of MySQL's `INSERT IGNORE`.
    (insert_ignore_rows $context:tt $(#[$doc:meta])*) => {
        $crate::insert_rows_methods!(InsertIgnoreSet $context $(#[$doc])*);
    };
    (insert_columns_rows ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, T, Targets> $B<$($g)*, S, $crate::builder::InsertColumnsSet<Targets>, T>
        where
            T: $crate::SQLTable<$a, $SchemaType, $V> + $crate::InsertSelectTable,
        {
            /// Inserts the rows of a SELECT into the chosen columns.
            ///
            /// The query's columns must match the target columns in number,
            /// order, type and nullability, and the query must pass the usual
            /// scope and GROUP BY checks. All of this is checked at compile
            /// time.
            $(#[$doc])*
            #[inline]
            pub fn select<Q, Row, RequiredProof, ColumnsProof, ScopeProof, AggProof>(
                self,
                query: Q,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T>
            where
                Targets: $crate::IncludesRequired<T::RequiredColumns, RequiredProof>,
                Q: $crate::builder::IntoSelectQuery<$a, $V, S, Row>,
                Q::State: $crate::ClauseAllowed<$crate::clause::Source>,
                Q::Marker: $crate::PartialInsertSelectCompatible<$a, $V, Targets, ColumnsProof>
                    + $crate::MarkerScopeValidFor<ScopeProof>
                    + $crate::MarkerAggValidFor<Q::Grouped, AggProof>,
            {
                $crate::method_body!($mode $B, self.select(query), self.sql.append(query.into_select_sql()))
            }

            /// Inserts the rows of a raw SELECT into the chosen columns.
            ///
            /// Only the list of columns is checked (it must have every
            /// required one), not the query. Prefer [`select`](Self::select).
            #[inline]
            pub fn select_raw<Q, RequiredProof>(
                self,
                query: Q,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T>
            where
                Targets: $crate::IncludesRequired<T::RequiredColumns, RequiredProof>,
                Q: $crate::ToSQL<$a, $V>,
            {
                $crate::method_body!($mode $B, self.select_raw(query), self.sql.append(query.into_sql()))
            }
        }
    };
    (upsert_where ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        $crate::change_where! {
            $B $mode [$($g)*] $a $V; InsertDoUpdateSet InsertOnConflictSet
            /// Adds a WHERE clause to `DO UPDATE`: a conflicting row is only
            /// updated when the condition is true.
            ///
            /// The condition may only read the target table.
            $(#[$doc])*
        }
    };
    (update_set ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, T> $B<$($g)*, S, $crate::builder::UpdateInitial, T>
        where
            T: $crate::SQLTable<$a, $SchemaType, $V>,
        {
            /// Adds the SET clause: the new values, as the table's `Update*`
            /// model.
            ///
            /// The model's type records that at least one column is set; an
            /// empty model does not compile. A `where` is required next.
            $(#[$doc])*
            #[inline]
            pub fn set(
                self,
                values: T::Update,
            ) -> $B<$($g)*, S, $crate::builder::UpdateSetClauseSet, T> {
                $crate::method_body!($mode $B, self.set(values), $crate::helpers::set::<T, $SchemaType, $V>(self.sql, values))
            }
        }
    };
    (update_where ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        $crate::change_where! {
            $B $mode [$($g)*] $a $V; UpdateSetClauseSet UpdateWhereSet
            /// Adds a WHERE clause: which rows to update.
            ///
            /// It is required; `r#where(true)` updates every row on purpose.
            /// The condition may only read the updated table.
            $(#[$doc])*
        }
    };
    // Only PostgreSQL builds UPDATE ... FROM.
    (update_from ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, T> $B<$($g)*, S, $crate::builder::UpdateSetClauseSet, T> {
            /// Adds a FROM source, whose columns the condition and RETURNING
            /// can read.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn from<Source>(
                self,
                source: Source,
            ) -> $B<
                $($g)*,
                S,
                $crate::builder::UpdateFromSet,
                T,
                $crate::Cons<Source, $crate::Nil>,
            >
            where
                Source: $crate::ToSQL<$a, $V> + $crate::ScopeEntry,
            {
                $crate::method_body!($mode $B, self.from(source), $crate::helpers::from(self.sql, source))
            }
        }

        $crate::change_where! {
            $B $mode [$($g)*] $a $V; UpdateFromSet UpdateWhereSet
            /// Adds a WHERE clause: which rows to update, and which row of the
            /// FROM source each goes with.
            ///
            /// The condition may read the updated table and the FROM source.
        }
    };
    (delete_where ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        $crate::change_where! {
            $B $mode [$($g)*] $a $V; DeleteInitial DeleteWhereSet
            /// Adds a WHERE clause: which rows to delete.
            ///
            /// It is required; `r#where(true)` deletes every row on purpose.
            /// The condition may only read the target table.
            $(#[$doc])*
        }
    };
    // MySQL has no RETURNING.
    (returning ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, State, T, M> $B<$($g)*, S, State, T, M>
        where
            State: $crate::builder::ReturningAllowed,
        {
            /// Adds a RETURNING clause: the statement returns columns of the
            /// rows it inserted, updated or deleted.
            ///
            /// Takes the same columns as `select`: one, a tuple, or `()` for
            /// all. They may only read the target table (and the FROM source
            /// of an UPDATE). Rows an INSERT skipped because of
            /// `ON CONFLICT DO NOTHING` are not returned.
            $(#[$doc])*
            #[inline]
            #[allow(clippy::type_complexity)]
            pub fn returning<Columns, ScopeProof>(
                self,
                columns: Columns,
            ) -> $B<
                $($g)*,
                S,
                State::Returning,
                T,
                $crate::Scoped<Columns::Marker, $crate::Cons<T, $crate::Nil>>,
                <Columns::Marker as $crate::ResolveRow<T>>::Row,
            >
            where
                Columns: $crate::ToSQL<$a, $V> + $crate::expr::ExprSources + $crate::IntoSelectTarget,
                Columns::Sources: $crate::scope::RowSources + $crate::scope::SourcesIn<$crate::Cons<T, M>, ScopeProof>,
                Columns::Marker: $crate::ResolveRow<T>,
            {
                $crate::method_body!($mode $B, self.returning(columns), $crate::helpers::returning(self.sql, columns))
            }
        }
    };
}

/// The methods that start a SELECT, UPDATE or DELETE, or add a CTE.
///
/// A query builder keeps itself when it starts a statement (`&self`); a
/// driver's builder is used up (`self`).
#[doc(hidden)]
#[macro_export]
macro_rules! start_methods {
    ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty; [$($receiver:tt)+] $self:ident; $(#[$doc:meta])*) => {
        impl<$($g)*, S, State: StartState> $B<$($g)*, S, State> {
            /// Starts a `SELECT` of the given columns.
            ///
            /// Pass one column or expression, a tuple of them, or `()` for
            /// every column of the FROM source and of joined sources. Continue
            /// with [`from`](Self::from).
            $(#[$doc])*
            pub fn select<Columns>(
                $($receiver)+,
                columns: Columns,
            ) -> $B<$($g)*, S, $crate::builder::SelectInitial, (), Columns::Marker>
            where
                Columns: $crate::ToSQL<$a, $V> + $crate::IntoSelectTarget,
            {
                $crate::method_body!($mode $B, $self.select(columns), $crate::helpers::start_statement(&$self.sql, $crate::helpers::select(columns)))
            }

            /// Starts a `SELECT DISTINCT`, which drops duplicate rows.
            ///
            /// `order_by` can only read columns that the query selects.
            pub fn select_distinct<Columns>(
                $($receiver)+,
                columns: Columns,
            ) -> $B<$($g)*, S, $crate::builder::SelectInitial, (), Columns::Marker, (), $crate::row::DistinctRows>
            where
                Columns: $crate::ToSQL<$a, $V> + $crate::IntoSelectTarget,
            {
                $crate::method_body!($mode $B, $self.select_distinct(columns), $crate::helpers::start_statement(&$self.sql, $crate::helpers::select_distinct(columns)))
            }

            $crate::start_change!($B $mode $a $V; $SchemaType; [$($receiver)+] $self; [$($g)*] update UpdateInitial
                #[doc = "Starts an `UPDATE table`. Continue with `set`."]);
            $crate::start_change!($B $mode $a $V; $SchemaType; [$($receiver)+] $self; [$($g)*] delete DeleteInitial
                #[doc = "Starts a `DELETE FROM table`. Continue with `where`."]);

            /// Adds a common table expression to the statement's WITH clause.
            ///
            /// Make one with a SELECT's `into_cte`, then read it with a
            /// reference: `db.with(&cte).select(..).from(&cte)`. Chain more
            /// `with` calls to add more; each may read those before it.
            pub fn with<Cte>(
                $($receiver)+,
                cte: &Cte,
            ) -> $B<$($g)*, S, $crate::builder::CTEInit>
            where
                Cte: $crate::cte::CTEDefinition<$a, $V>,
            {
                $crate::method_body!($mode $B, $self.with(cte), $crate::helpers::with(&$self.sql, cte.cte_definition()))
            }
        }
    };
}

/// One method that starts an INSERT, UPDATE or DELETE. It is named like the
/// function of [`helpers`](crate::helpers) that renders it.
#[doc(hidden)]
#[macro_export]
macro_rules! start_change {
    ($B:ident $mode:ident $a:lifetime $V:ty; $SchemaType:ty; [$($receiver:tt)+] $self:ident; [$($g:tt)*] $name:ident $state:ident $(#[$doc:meta])*) => {
        $(#[$doc])*
        pub fn $name<Target>(
            $($receiver)+,
            table: Target,
        ) -> $B<$($g)*, S, $crate::builder::$state, Target>
        where
            Target: $crate::SQLTable<$a, $SchemaType, $V>,
        {
            $crate::method_body!($mode $B, $self.$name(table), $crate::helpers::start_statement(&$self.sql, $crate::helpers::$name::<Target, $SchemaType, $V>(&table)))
        }
    };
}

/// The methods that give an INSERT its rows, in one state.
#[doc(hidden)]
#[macro_export]
macro_rules! insert_rows_methods {
    ($state:ident ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $SchemaType:ty) $(#[$doc:meta])*) => {
        impl<$($g)*, S, T> $B<$($g)*, S, $crate::builder::$state, T>
        where
            T: $crate::SQLTable<$a, $SchemaType, $V>,
        {
            /// Inserts the given rows, each built with the table's `Insert*`
            /// model.
            ///
            /// A column a row does not set gets its database default. When
            /// rows set different columns, the statement lists every column
            /// any of them sets. An empty list inserts nothing.
            $(#[$doc])*
            #[inline]
            pub fn values<I, Set>(
                self,
                rows: I,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T>
            where
                I: IntoIterator<Item = T::Insert<Set>>,
            {
                $crate::method_body!($mode $B, self.values(rows), $crate::helpers::insert_rows(self.sql, rows))
            }

            /// Inserts one row, built with the table's `Insert*` model. See
            /// [`values`](Self::values).
            #[inline]
            pub fn value<Set>(
                self,
                row: T::Insert<Set>,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T> {
                self.values([row])
            }

            /// Chooses the columns to insert into, in order, for an
            /// `INSERT ... SELECT`.
            ///
            /// The list must have every required column (non-null, without a
            /// default). Continue with `select`, whose columns must match
            /// these in number, order and type.
            #[inline]
            pub fn columns<Columns>(
                self,
                columns: Columns,
            ) -> $B<$($g)*, S, $crate::builder::InsertColumnsSet<Columns::Columns>, T>
            where
                Columns: $crate::InsertTargetColumns<$a, $V, T>,
            {
                $crate::method_body!($mode $B, self.columns(columns), self.sql.append(columns.into_target_columns_sql()))
            }

            /// Inserts the rows of a SELECT into every column that can be
            /// inserted into.
            ///
            /// The query's columns must match those columns in number, order,
            /// type and nullability, and the query must pass the usual scope
            /// and GROUP BY checks. All of this is checked at compile time. To
            /// fill only some columns, call [`columns`](Self::columns) first.
            #[inline]
            pub fn select<Q, Row, ColumnsProof, ScopeProof, AggProof>(
                self,
                query: Q,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T>
            where
                T: $crate::InsertSelectTable,
                Q: $crate::builder::IntoSelectQuery<$a, $V, S, Row>,
                Q::State: $crate::ClauseAllowed<$crate::clause::Source>,
                Q::Marker: $crate::InsertSelectCompatible<$a, $V, T, Row, ColumnsProof>
                    + $crate::MarkerScopeValidFor<ScopeProof>
                    + $crate::MarkerAggValidFor<Q::Grouped, AggProof>,
            {
                $crate::method_body!($mode $B, self.select(query), self.sql.append(T::insert_columns_sql::<$V>()).append(query.into_select_sql()))
            }

            /// Inserts the rows of a raw SELECT, with no list of target
            /// columns.
            ///
            /// Nothing about the query is checked: not its column count,
            /// types, nullability, sources or aggregates. Prefer
            /// [`select`](Self::select).
            #[inline]
            pub fn select_raw<Q>(
                self,
                query: Q,
            ) -> $B<$($g)*, S, $crate::builder::InsertValuesSet, T>
            where
                Q: $crate::ToSQL<$a, $V>,
            {
                $crate::method_body!($mode $B, self.select_raw(query), self.sql.append(query.into_sql()))
            }
        }
    };
}

/// The WHERE clause of a statement that changes rows, in one state.
#[doc(hidden)]
#[macro_export]
macro_rules! change_where {
    ($B:ident $mode:ident [$($g:tt)*] $a:lifetime $V:ty; $from:ident $to:ident $(#[$doc:meta])*) => {
        impl<$($g)*, S, T, M> $B<$($g)*, S, $crate::builder::$from, T, M> {
            $(#[$doc])*
            #[inline]
            pub fn r#where<E, ScopeProof>(
                self,
                condition: E,
            ) -> $B<$($g)*, S, $crate::builder::$to, T, M>
            where
                E: $crate::expr::Expr<$a, $V>,
                E::SQLType: $crate::types::BooleanLike,
                E::Sources: $crate::scope::RowSources + $crate::scope::SourcesIn<$crate::Cons<T, M>, ScopeProof>,
            {
                $crate::method_body!($mode $B, self.r#where(condition), $crate::helpers::r#where(self.sql, condition))
            }
        }
    };
}
