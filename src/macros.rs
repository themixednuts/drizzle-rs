#[doc(hidden)]
macro_rules! drizzle_builder_join_impl {
    ($dialect:ident) => {
        drizzle_builder_join_impl!(@natural $dialect, natural, drizzle_core::InnerJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_left, drizzle_core::LeftJoin);
        drizzle_builder_join_impl!($dialect, left, drizzle_core::LeftJoin);
        drizzle_builder_join_impl!($dialect, left_outer, drizzle_core::LeftJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_left_outer, drizzle_core::LeftJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_right, drizzle_core::RightJoin);
        drizzle_builder_join_impl!($dialect, right, drizzle_core::RightJoin);
        drizzle_builder_join_impl!($dialect, right_outer, drizzle_core::RightJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_right_outer, drizzle_core::RightJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_full, drizzle_core::FullJoin);
        drizzle_builder_join_impl!($dialect, full, drizzle_core::FullJoin);
        drizzle_builder_join_impl!($dialect, full_outer, drizzle_core::FullJoin);
        drizzle_builder_join_impl!(@natural $dialect, natural_full_outer, drizzle_core::FullJoin);
        drizzle_builder_join_impl!($dialect, inner, drizzle_core::InnerJoin);
    };
    (@natural $dialect:ident, $type:ident, $kind:ty) => {
        pastey::paste! {
            /// Adds a NATURAL join: the database matches the columns both
            /// sides share by name, so it takes a source and no ON condition.
            pub fn [<$type _join>]<J: $dialect::helpers::JoinSource<'a>>(
                self,
                source: J,
            ) -> DrizzleBuilder<
                'd,
                Runner,
                Schema,
                SelectBuilder<'a, Schema, SelectJoinSet, J::JoinedTable, <M as drizzle_core::JoinStep<R, J::JoinedTable, $kind>>::Marker, <M as drizzle_core::JoinStep<R, J::JoinedTable, $kind>>::Row, G>,
                SelectJoinSet,
            >
            where
                M: drizzle_core::JoinStep<R, J::JoinedTable, $kind>,
            {
                self.map(|builder| builder.[<$type _join>](source))
            }
        }
    };
    ($dialect:ident, $type:ident, $kind:ty) => {
        pastey::paste! {
            /// Adds the join this method names: `left_join` renders `LEFT JOIN`,
            /// `full_outer_join` renders `FULL OUTER JOIN`, and so on.
            ///
            /// Pass a table to join on its foreign key to the previous table
            /// (the `FROM` table, or the table joined last), or a
            /// `(table, condition)` pair to give the `ON` condition yourself.
            /// After a `LEFT`, `RIGHT`, or `FULL` join, the columns of a side
            /// that can be missing decode as `Option<T>`; this is checked when
            /// the query runs.
            pub fn [<$type _join>]<J: $dialect::helpers::JoinArg<'a, T, Via>, Via>(
                self,
                arg: J,
            ) -> DrizzleBuilder<
                'd,
                Runner,
                Schema,
                SelectBuilder<'a, Schema, SelectJoinSet, J::JoinedTable, <M as drizzle_core::JoinStep<R, J::JoinedTable, $kind, J::OnSources>>::Marker, <M as drizzle_core::JoinStep<R, J::JoinedTable, $kind, J::OnSources>>::Row, G>,
                SelectJoinSet,
            >
            where
                M: drizzle_core::JoinStep<R, J::JoinedTable, $kind, J::OnSources>,
            {
                self.map(|builder| builder.[<$type _join>](arg))
            }
        }
    };
}

#[doc(hidden)]
macro_rules! drizzle_builder_lateral_join_impl {
    () => {
        drizzle_builder_lateral_join_impl!(@lateral inner_join_lateral, drizzle_core::InnerJoin);
        drizzle_builder_lateral_join_impl!(
            @lateral
            left_join_lateral,
            drizzle_core::LeftJoin,
            SelectionProof
        );
        drizzle_builder_lateral_join_impl!(@cross_lateral);
    };
    (@lateral $method:ident, $kind:ty $(, $proof:ident)?) => {
        /// Adds the lateral join this method names, with an `ON` condition.
        /// The joined subquery can read columns of the tables before it.
        #[inline]
        #[allow(clippy::type_complexity)]
        pub fn $method<J $(, $proof)?>(self, arg: J) -> DrizzleBuilder<
            'd,
            Runner,
            Schema,
            SelectBuilder<
                'a,
                Schema,
                SelectJoinSet,
                J::JoinedTable,
                <M as drizzle_core::JoinStep<R, J::JoinedTable, drizzle_core::Lateral<$kind>, J::OnSources>>::Marker,
                <M as drizzle_core::JoinStep<R, J::JoinedTable, drizzle_core::Lateral<$kind>, J::OnSources>>::Row,
                G,
            >,
            SelectJoinSet,
        >
        where
            J: drizzle_core::LateralArg<'a, drizzle_postgres::values::PostgresValue<'a>>,
            M: drizzle_core::JoinStep<R, J::JoinedTable, drizzle_core::Lateral<$kind>, J::OnSources>
                $(+ drizzle_core::LeftLateralSelection<$proof>)?,
        {
            self.map(|builder| builder.$method(arg))
        }
    };
    (@cross_lateral) => {
        /// Adds a `CROSS JOIN LATERAL`: the joined subquery can read columns of
        /// the tables before it, and there is no `ON` condition.
        #[inline]
        #[allow(clippy::type_complexity)]
        pub fn cross_join_lateral<Source>(
            self,
            source: Source,
        ) -> DrizzleBuilder<
            'd,
            Runner,
            Schema,
            SelectBuilder<
                'a,
                Schema,
                SelectJoinSet,
                Source::JoinedTable,
                <M as drizzle_core::JoinStep<R, Source::JoinedTable, drizzle_core::Lateral<drizzle_core::InnerJoin>>>::Marker,
                <M as drizzle_core::JoinStep<R, Source::JoinedTable, drizzle_core::Lateral<drizzle_core::InnerJoin>>>::Row,
                G,
            >,
            SelectJoinSet,
        >
        where
            Source: drizzle_core::LateralSource<
                'a,
                drizzle_postgres::values::PostgresValue<'a>,
            >,
            M: drizzle_core::JoinStep<R, Source::JoinedTable, drizzle_core::Lateral<drizzle_core::InnerJoin>>,
        {
            self.map(|builder| builder.cross_join_lateral(source))
        }
    };
}

#[doc(hidden)]
macro_rules! drizzle_pg_builder_join_using_impl {
    () => {
        drizzle_pg_builder_join_using_impl!(left, drizzle_core::LeftJoin);
        drizzle_pg_builder_join_using_impl!(left_outer, drizzle_core::LeftJoin);
        drizzle_pg_builder_join_using_impl!(right, drizzle_core::RightJoin);
        drizzle_pg_builder_join_using_impl!(right_outer, drizzle_core::RightJoin);
        drizzle_pg_builder_join_using_impl!(full, drizzle_core::FullJoin);
        drizzle_pg_builder_join_using_impl!(full_outer, drizzle_core::FullJoin);
        drizzle_pg_builder_join_using_impl!(inner, drizzle_core::InnerJoin);

        /// Adds `JOIN table USING (columns)`: the join matches the listed
        /// columns, which both sides must have.
        pub fn join_using<U: drizzle_postgres::traits::PostgresTable<'a>>(
            self,
            table: U,
            columns: impl drizzle_core::ToSQL<'a, drizzle_postgres::values::PostgresValue<'a>>,
        ) -> DrizzleBuilder<
            'd,
            Runner,
            Schema,
            SelectBuilder<
                'a,
                Schema,
                SelectJoinSet,
                U,
                <M as drizzle_core::JoinStep<R, U, drizzle_core::InnerJoin>>::Marker,
                <M as drizzle_core::JoinStep<R, U, drizzle_core::InnerJoin>>::Row,
                G,
            >,
            SelectJoinSet,
        >
        where
            M: drizzle_core::JoinStep<R, U, drizzle_core::InnerJoin>,
        {
            self.map(|builder| builder.join_using(table, columns))
        }
    };
    ($type:ident, $kind:ty) => {
        pastey::paste! {
            /// Adds the join this method names with a `USING (columns)`
            /// clause: `left_join_using` renders `LEFT JOIN table USING (...)`.
            pub fn [<$type _join_using>]<U: drizzle_postgres::traits::PostgresTable<'a>>(
                self,
                table: U,
                columns: impl drizzle_core::ToSQL<'a, drizzle_postgres::values::PostgresValue<'a>>,
            ) -> DrizzleBuilder<
                'd,
                Runner,
                Schema,
                SelectBuilder<
                    'a,
                    Schema,
                    SelectJoinSet,
                    U,
                    <M as drizzle_core::JoinStep<R, U, $kind>>::Marker,
                    <M as drizzle_core::JoinStep<R, U, $kind>>::Row,
                    G,
                >,
                SelectJoinSet,
            >
            where
                M: drizzle_core::JoinStep<R, U, $kind>,
            {
                self.map(|builder| builder.[<$type _join_using>](table, columns))
            }
        }
    };
}

#[doc(hidden)]
macro_rules! transaction_constructors {
    ($dialect:ident, $module:ident, $value:ident, $table:ident; [$($conn_lt:lifetime),*]) => {
        /// Starts a `SELECT` query inside the transaction.
        pub fn select<'tx, 'q, T>(
            &'tx self,
            query: T,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            SelectBuilder<'q, Schema, SelectInitial, (), T::Marker>,
            SelectInitial,
        >
        where
            T: drizzle_core::ToSQL<'q, $value<'q>> + drizzle_core::IntoSelectTarget,
        {
            use $dialect::builder::QueryBuilder;

            let builder = QueryBuilder::new::<Schema>().select(query);

            TransactionBuilder::new(self, builder)
        }

        /// Starts a `SELECT DISTINCT` query inside the transaction.
        pub fn select_distinct<'tx, 'q, T>(
            &'tx self,
            query: T,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            SelectBuilder<'q, Schema, SelectInitial, (), T::Marker>,
            SelectInitial,
        >
        where
            T: drizzle_core::ToSQL<'q, $value<'q>> + drizzle_core::IntoSelectTarget,
        {
            use $dialect::builder::QueryBuilder;

            let builder = QueryBuilder::new::<Schema>().select_distinct(query);

            TransactionBuilder::new(self, builder)
        }

        /// Counts the rows of `source` inside the transaction:
        /// `SELECT COUNT(*) FROM source`. See `Drizzle::count`.
        pub fn count<'tx, 'q, Source>(
            &'tx self,
            source: Source,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            crate::builder::$module::CountSelect<'q, Schema, Source>,
            $dialect::builder::SelectFromSet,
        >
        where
            Source: drizzle_core::ToSQL<'q, $value<'q>> + drizzle_core::ScopeEntry,
            crate::builder::CountMarker<'q, $value<'q>>: drizzle_core::ResolveRow<Source>,
        {
            use $dialect::builder::QueryBuilder;

            let builder = QueryBuilder::new::<Schema>()
                .select(drizzle_core::expr::count(()))
                .from(source);
            TransactionBuilder::new(self, builder)
        }

        /// Starts an `INSERT` inside the transaction.
        pub fn insert<'tx, 'q, Table>(
            &'tx self,
            table: Table,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            InsertBuilder<'q, Schema, InsertInitial, Table>,
            InsertInitial,
        >
        where
            Table: $table<'q>,
        {
            let builder = QueryBuilder::new::<Schema>().insert(table);
            TransactionBuilder::new(self, builder)
        }

        /// Starts an `UPDATE` inside the transaction.
        pub fn update<'tx, 'q, Table>(
            &'tx self,
            table: Table,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            UpdateBuilder<'q, Schema, UpdateInitial, Table>,
            UpdateInitial,
        >
        where
            Table: $table<'q>,
        {
            let builder = QueryBuilder::new::<Schema>().update(table);
            TransactionBuilder::new(self, builder)
        }

        /// Starts a `DELETE` inside the transaction.
        pub fn delete<'tx, 'q, T>(
            &'tx self,
            table: T,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            DeleteBuilder<'q, Schema, DeleteInitial, T>,
            DeleteInitial,
        >
        where
            T: $table<'q>,
        {
            let builder = QueryBuilder::new::<Schema>().delete(table);
            TransactionBuilder::new(self, builder)
        }

        /// Starts a query with a common table expression (`WITH ...`) inside the
        /// transaction.
        pub fn with<'tx, 'q, C>(
            &'tx self,
            cte: &C,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            QueryBuilder<'q, Schema, builder::CTEInit>,
            builder::CTEInit,
        >
        where
            C: builder::CTEDefinition<'q>,
        {
            let builder = QueryBuilder::new::<Schema>().with(cte);
            TransactionBuilder::new(self, builder)
        }
    };
}

#[doc(hidden)]
macro_rules! sqlite_transaction_constructors {
    ($($conn_lt:lifetime),*) => {
        transaction_constructors!(drizzle_sqlite, sqlite, SQLiteValue, SQLiteTable; [$($conn_lt),*]);
    };
}

#[doc(hidden)]
macro_rules! postgres_transaction_constructors {
    ($($conn_lt:lifetime),*) => {
        transaction_constructors!(drizzle_postgres, postgres, PostgresValue, PostgresTable; [$($conn_lt),*]);

        /// Starts a `SELECT DISTINCT ON (...)` query inside the transaction.
        pub fn select_distinct_on<'tx, 'q, On, Columns>(
            &'tx self,
            on: On,
            columns: Columns,
        ) -> TransactionBuilder<
            'tx,
            $($conn_lt,)*
            Schema,
            SelectBuilder<'q, Schema, SelectInitial, (), Columns::Marker>,
            SelectInitial,
        >
        where
            On: drizzle_core::ToSQL<'q, PostgresValue<'q>>,
            Columns: drizzle_core::ToSQL<'q, PostgresValue<'q>> + drizzle_core::IntoSelectTarget,
        {
            use drizzle_postgres::builder::QueryBuilder;

            let builder = QueryBuilder::new::<Schema>().select_distinct_on(on, columns);

            TransactionBuilder::new(self, builder)
        }
    };
}
