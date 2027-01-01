//! What the query builders attached to a database handle or transaction share.
//!
//! Each dialect defines its own `DrizzleBuilder` with [`attached_builder!`]:
//! the dialect's query builder plus the runner that executes it. Its clause
//! methods come from [`drizzle_core::builder_methods!`] in `attached` mode, so
//! they have the signatures of the query builder's methods and call them.
//! [`start_methods!`] writes the methods of a handle or transaction that start
//! a query.

/// Defines `DrizzleBuilder` for one dialect, and what every attached builder
/// can do whatever its state.
macro_rules! attached_builder {
    ($(#[$doc:meta])* $Value:ident) => {
        $(#[$doc])*
        #[derive(Debug)]
        #[must_use = "a query builder does nothing until it runs (`.execute()`, `.all()`, `.get()`, ...)"]
        pub struct DrizzleBuilder<'db, Runner, Schema, Builder, State> {
            pub(crate) runner: Runner,
            pub(crate) builder: Builder,
            state: PhantomData<(Schema, State, &'db ())>,
        }

        /// The attached builder around a query builder in state `State`.
        type Attached<'db, 'q, Runner, Schema, State, T = (), M = (), R = (), G = ()> =
            DrizzleBuilder<'db, Runner, Schema, SelectBuilder<'q, Schema, State, T, M, R, G>, State>;

        impl<'db, Runner, Schema, Builder, State>
            DrizzleBuilder<'db, Runner, Schema, Builder, State>
        {
            #[inline]
            pub(crate) const fn new(runner: Runner, builder: Builder) -> Self {
                Self {
                    runner,
                    builder,
                    state: PhantomData,
                }
            }

            /// Applies one clause to the query builder, keeping the runner.
            #[inline]
            fn map<Next, NextState>(
                self,
                clause: impl FnOnce(Builder) -> Next,
            ) -> DrizzleBuilder<'db, Runner, Schema, Next, NextState> {
                DrizzleBuilder::new(self.runner, clause(self.builder))
            }

            /// Lets go of the database handle and returns the query builder.
            ///
            /// Use it to keep a query as a subquery, a set operand or the
            /// source of an `INSERT ... SELECT` when the handle can only be
            /// borrowed by one query at a time.
            pub fn detach(self) -> Builder {
                self.builder
            }
        }

        impl<'q, Runner, Schema, Builder, State> ToSQL<'q, $Value<'q>>
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: ToSQL<'q, $Value<'q>>,
        {
            fn to_sql(&self) -> drizzle_core::SQL<'q, $Value<'q>> {
                self.builder.to_sql()
            }

            fn into_sql(self) -> drizzle_core::SQL<'q, $Value<'q>> {
                self.builder.into_sql()
            }
        }

        impl<'q, Runner, Schema, Row, Builder, State> IntoSelectQuery<'q, $Value<'q>, Schema, Row>
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: IntoSelectQuery<'q, $Value<'q>, Schema, Row>,
        {
            type State = Builder::State;
            type Marker = Builder::Marker;
            type Grouped = Builder::Grouped;

            fn into_select_sql(self) -> drizzle_core::SQL<'q, $Value<'q>> {
                self.builder.into_select_sql()
            }
        }

        impl<'q, Runner, Schema, Builder, State> drizzle_core::expr::Expr<'q, $Value<'q>>
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: drizzle_core::expr::Expr<'q, $Value<'q>>,
        {
            type SQLType = Builder::SQLType;
            type Nullable = Builder::Nullable;
            type Aggregate = Builder::Aggregate;
        }

        impl<Runner, Schema, Builder, State> drizzle_core::expr::SelectQuery
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: drizzle_core::expr::SelectQuery,
        {
        }

        impl<Runner, Schema, Builder, State> drizzle_core::expr::ExprSources
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: drizzle_core::expr::ExprSources,
        {
            type Sources = Builder::Sources;
        }

        impl<Runner, Schema, Builder, State> drizzle_core::expr::HasAggStatus
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: drizzle_core::expr::HasAggStatus,
        {
            type Status = Builder::Status;
        }

        impl<Runner, Schema, Builder, State> drizzle_core::ExprValueType
            for DrizzleBuilder<'_, Runner, Schema, Builder, State>
        where
            Builder: drizzle_core::ExprValueType,
        {
            type ValueType = Builder::ValueType;
            type OrNull = Builder::OrNull;
        }

        impl<'q, Runner, Schema, State, T, M, R, G>
            Attached<'_, 'q, Runner, Schema, State, T, M, R, G>
        where
            Runner: crate::builder::prepared::Prepares,
        {
            /// Renders this query once into a reusable prepared statement.
            ///
            /// Put [`placeholder`](drizzle_core::SQLColumn::placeholder)s where
            /// values change between runs, then run the statement with
            /// `.execute(conn, params)`, `.all(conn, params)`, or
            /// `.get(conn, params)`, binding each placeholder by name in any
            /// order (`name.bind(value)`). A binding has the placeholder
            /// column's type, so a value of the wrong type does not compile.
            ///
            /// Drivers that can reuse a statement already do so for plain
            /// queries, so repeating a query is no reason to prepare it.
            /// Prepare it to bind values by name, or to render the SQL only
            /// once in a hot loop.
            ///
            /// The statement is detached from the handle or transaction:
            /// running it takes an explicit connection. To run it inside a
            /// transaction, pass it to the transaction's own `all`, `get` or
            /// `execute`; on the SQLite drivers, `tx.inner()` works as the
            /// connection too.
            #[inline]
            #[must_use]
            pub fn prepare(
                self,
            ) -> crate::builder::prepared::PreparedStatement<
                'q,
                $Value<'q>,
                Runner::PreparedDriver,
                M,
                R,
                G,
            >
            where
                State: drizzle_core::builder::ExecutableState,
            {
                crate::builder::prepared::PreparedStatement::new(
                    drizzle_core::prepared::prepare_render_with(
                        &self.builder.sql,
                        <Runner::PreparedDriver as crate::builder::prepared::PreparedDriver>::PARAM_STYLE,
                    ),
                )
            }
        }

        #[cfg(feature = "query")]
        pub(crate) use crate::builder::relational::QueryRowFormat;

        /// A relational query (`db.query(table)`) attached to a handle or
        /// transaction.
        #[cfg(feature = "query")]
        pub type DrizzleQueryBuilder<
            'db,
            'q,
            Runner,
            Schema,
            T,
            Rels = (),
            Cols = drizzle_core::query::AllColumns,
            Cl = drizzle_core::query::Clauses,
        > = crate::builder::relational::DrizzleQueryBuilder<
            'db,
            'q,
            $Value<'q>,
            Runner,
            Schema,
            T,
            Rels,
            Cols,
            Cl,
        >;

        /// A relational query rendered once, to run many times.
        #[cfg(feature = "query")]
        pub type DrizzlePreparedQuery<'q, Driver, T, Rels, Cols> =
            crate::builder::relational::DrizzlePreparedQuery<'q, $Value<'q>, Driver, T, Rels, Cols>;
    };
}
pub(crate) use attached_builder;

/// Defines `DrizzleOnConflictBuilder`, and the methods that start and finish
/// an `ON CONFLICT` clause. MySQL has none.
macro_rules! attached_on_conflict {
    (
        $Value:ident, $SchemaType:ident, $Output:ident;
        $(#[$on_conflict:meta])* on_conflict;
        $(#[$on_conflict_do_nothing:meta])* on_conflict_do_nothing;
        $(#[$do_nothing:meta])* do_nothing;
        $(#[$do_update:meta])* do_update;
    ) => {
        /// The `ON CONFLICT` target of an insert, waiting for its action.
        ///
        /// Finish it with [`do_nothing`](Self::do_nothing) or
        /// [`do_update`](Self::do_update).
        #[must_use = "a query builder does nothing until it runs (`.execute()`, `.all()`, `.get()`, ...)"]
        pub struct DrizzleOnConflictBuilder<'db, Runner, Builder> {
            runner: Runner,
            builder: Builder,
            db: PhantomData<&'db ()>,
        }

        impl<Runner, Builder> DrizzleOnConflictBuilder<'_, Runner, Builder> {
            const fn new(runner: Runner, builder: Builder) -> Self {
                Self {
                    runner,
                    builder,
                    db: PhantomData,
                }
            }
        }

        impl<'q, Runner, Schema, Table>
            DrizzleOnConflictBuilder<'_, Runner, OnConflictBuilder<'q, Schema, Table>>
        {
            /// Restricts the conflict target to rows matching `condition`, to
            /// match a partial unique index:
            /// `ON CONFLICT (columns) WHERE condition`.
            ///
            /// The condition may only read the target table.
            pub fn r#where<E, ScopeProof>(mut self, condition: E) -> Self
            where
                E: drizzle_core::expr::Expr<'q, $Value<'q>>,
                E::SQLType: drizzle_core::types::BooleanLike,
                E::Sources: drizzle_core::scope::RowSources + drizzle_core::scope::SourcesIn<
                        drizzle_core::Cons<Table, drizzle_core::Nil>,
                        ScopeProof,
                    >,
            {
                self.builder = self.builder.r#where(condition);
                self
            }
        }

        impl<'db, 'q, Runner, Schema, Table, Target>
            DrizzleOnConflictBuilder<
                'db,
                Runner,
                drizzle_core::builder::OnConflictBuilder<
                    'q,
                    $Value<'q>,
                    Schema,
                    Table,
                    $Output,
                    Target,
                >,
            >
        where
            Table: drizzle_core::SQLTable<'q, $SchemaType, $Value<'q>>,
        {
            /// Skips the rows that conflict on the target:
            /// `ON CONFLICT (columns) DO NOTHING`.
            $(#[$do_nothing])*
            pub fn do_nothing(
                self,
            ) -> Attached<'db, 'q, Runner, Schema, InsertOnConflictSet, Table> {
                DrizzleBuilder::new(self.runner, self.builder.do_nothing())
            }

            /// Updates the row that is there instead:
            /// `ON CONFLICT (columns) DO UPDATE SET ...`.
            ///
            /// `set` is the table's `Update*` model. Chain `r#where` to update
            /// only some of the conflicting rows.
            $(#[$do_update])*
            pub fn do_update(
                self,
                set: Table::Update,
            ) -> Attached<'db, 'q, Runner, Schema, InsertDoUpdateSet, Table> {
                DrizzleBuilder::new(self.runner, self.builder.do_update(set))
            }
        }

        impl<'db, 'q, Runner, Schema, Table>
            Attached<'db, 'q, Runner, Schema, InsertValuesSet, Table>
        {
            /// Starts `ON CONFLICT (columns)`, for rows that would violate a
            /// unique constraint on the target.
            ///
            /// The target is a primary key column, a unique column, or a
            /// unique index of the table. Finish with `do_nothing` or
            /// `do_update`.
            $(#[$on_conflict])*
            pub fn on_conflict<Target: ConflictTarget<Table>>(
                self,
                target: Target,
            ) -> DrizzleOnConflictBuilder<'db, Runner, OnConflictBuilder<'q, Schema, Table>> {
                DrizzleOnConflictBuilder::new(self.runner, self.builder.on_conflict(target))
            }

            /// Adds `ON CONFLICT DO NOTHING` with no target: rows that violate
            /// any unique constraint are skipped.
            $(#[$on_conflict_do_nothing])*
            pub fn on_conflict_do_nothing(
                self,
            ) -> Attached<'db, 'q, Runner, Schema, InsertOnConflictSet, Table> {
                self.map(|builder| builder.on_conflict_do_nothing())
            }
        }
    };
}
pub(crate) use attached_on_conflict;

/// Writes the methods of a database handle or transaction that start a query.
///
/// `runner` is what the query keeps to run on, and `receiver` how the methods
/// take the handle. The attributes given for a method are extra docs.
macro_rules! start_methods {
    ($dialect:tt; $runner:ty; [$($receiver:tt)+] $this:ident) => {
        $crate::builder::attached::start_methods! {
            $dialect; $runner; [$($receiver)+] $this;
            select; select_distinct; count; insert; update; delete; with;
        }
    };
    (
        ($module:ident, $dialect:ident, $Value:ident, $SchemaType:ident);
        $runner:ty; [$($receiver:tt)+] $this:ident;
        $(#[$select:meta])* select;
        $(#[$select_distinct:meta])* select_distinct;
        $(#[$count:meta])* count;
        $(#[$insert:meta])* insert;
        $(#[$update:meta])* update;
        $(#[$delete:meta])* delete;
        $(#[$with:meta])* with;
    ) => {
        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts a `SELECT` query.
            ///
            /// `columns` is what to select: `()` for every column of the
            /// `FROM` source, a column, a tuple of columns and expressions, or
            /// the `Select` marker of a `FromRow` type. Follow it with
            /// `.from(..)`.
            $(#[$select])*
            select [Columns] [
                Columns: drizzle_core::ToSQL<'q, $dialect::values::$Value<'q>>
                    + drizzle_core::IntoSelectTarget,
            ] (columns: Columns) -> SelectInitial, (), Columns::Marker;
        }
        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts a `SELECT DISTINCT` query, which drops duplicate rows.
            /// See [`select`](Self::select).
            $(#[$select_distinct])*
            select_distinct [Columns] [
                Columns: drizzle_core::ToSQL<'q, $dialect::values::$Value<'q>>
                    + drizzle_core::IntoSelectTarget,
            ] (columns: Columns) -> SelectInitial, (), Columns::Marker, (), drizzle_core::row::DistinctRows;
        }

        /// Counts the rows of `source`: `SELECT COUNT(*) FROM source`.
        ///
        /// `source` is anything `.from(..)` accepts. Add `.r#where(..)` to
        /// count only the matching rows; `.get()` returns the count as an
        /// `i64`. The query is also a scalar subquery: compare against it, or
        /// select it as a column, where it decodes as `Option<i64>` (name it
        /// with `alias(..)`). Its condition may read the outer query's columns
        /// to count per row.
        $(#[$count])*
        pub fn count<'db, 'q, Source>(
            $($receiver)+,
            source: Source,
        ) -> $crate::builder::$module::common::DrizzleBuilder<
            'db,
            $runner,
            Schema,
            $dialect::builder::QueryBuilder<
                'q,
                Schema,
                drizzle_core::builder::SelectFromSet,
                Source,
                drizzle_core::FromMarker<
                    $crate::builder::CountMarker<'q, $dialect::values::$Value<'q>>,
                    Source,
                >,
                <$crate::builder::CountMarker<'q, $dialect::values::$Value<'q>> as drizzle_core::ResolveRow<Source>>::Row,
            >,
            drizzle_core::builder::SelectFromSet,
        >
        where
            Source: drizzle_core::ToSQL<'q, $dialect::values::$Value<'q>> + drizzle_core::ScopeEntry,
            $crate::builder::CountMarker<'q, $dialect::values::$Value<'q>>:
                drizzle_core::ResolveRow<Source>,
        {
            $crate::builder::$module::common::DrizzleBuilder::new(
                $this,
                $dialect::builder::QueryBuilder::new::<Schema>()
                    .select(drizzle_core::expr::count(()))
                    .from(source),
            )
        }

        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts an `INSERT` into `table`.
            ///
            /// Follow it with `.values(..)` and `Insert*` models, or with
            /// `.select(..)` to insert a query's rows.
            $(#[$insert])*
            insert [Table] [
                Table: drizzle_core::SQLTable<
                    'q,
                    $dialect::common::$SchemaType,
                    $dialect::values::$Value<'q>,
                >,
            ] (table: Table) -> InsertInitial, Table;
        }
        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts an `UPDATE` of `table`.
            ///
            /// Follow it with `.set(..)` and an `Update*` model, then
            /// `.r#where(..)`; `.r#where(true)` updates every row.
            $(#[$update])*
            update [Table] [
                Table: drizzle_core::SQLTable<
                    'q,
                    $dialect::common::$SchemaType,
                    $dialect::values::$Value<'q>,
                >,
            ] (table: Table) -> UpdateInitial, Table;
        }
        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts a `DELETE` from `table`.
            ///
            /// It runs once `.r#where(..)` picks the rows; `.r#where(true)`
            /// deletes every row.
            $(#[$delete])*
            delete [Table] [
                Table: drizzle_core::SQLTable<
                    'q,
                    $dialect::common::$SchemaType,
                    $dialect::values::$Value<'q>,
                >,
            ] (table: Table) -> DeleteInitial, Table;
        }
        $crate::builder::attached::start_methods! { @method
            $module $dialect [$($receiver)+] $this; $runner;
            /// Starts a query with a common table expression:
            /// `WITH name AS (...)`.
            ///
            /// Make the CTE with `.into_cte(..)` on a select query, then pass
            /// it here and select from it.
            $(#[$with])*
            with [Cte] [
                Cte: drizzle_core::cte::CTEDefinition<'q, $dialect::values::$Value<'q>>,
            ] (cte: &Cte) -> CTEInit;
        }
    };
    (
        @method $module:ident $dialect:ident [$($receiver:tt)+] $this:ident; $runner:ty;
        $(#[$doc:meta])*
        $name:ident [$($param:ident),+] [$($bounds:tt)*] ($($arg:ident: $Arg:ty),+)
            -> $State:ident $(, $Output:ty)*;
    ) => {
        $(#[$doc])*
        pub fn $name<'db, 'q, $($param),+>(
            $($receiver)+,
            $($arg: $Arg),+
        ) -> $crate::builder::$module::common::DrizzleBuilder<
            'db,
            $runner,
            Schema,
            $dialect::builder::QueryBuilder<
                'q,
                Schema,
                drizzle_core::builder::$State
                $(, $Output)*
            >,
            drizzle_core::builder::$State,
        >
        where
            $($bounds)*
        {
            $crate::builder::$module::common::DrizzleBuilder::new(
                $this,
                $dialect::builder::QueryBuilder::new::<Schema>().$name($($arg),+),
            )
        }
    };
}
pub(crate) use start_methods;
