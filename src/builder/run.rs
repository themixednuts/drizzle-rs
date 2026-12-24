//! One definition of `execute`, `all`, `rows` and `get` for every driver.
//!
//! Each driver has a `run` module with four functions of the same names. They
//! take the runner (a database handle or a transaction), the query and, to
//! read rows, how to decode one:
//!
//! ```ignore
//! fn execute(runner: &impl Runner, query: &SQL<V>) -> Result<u64>;
//! fn all<R>(.., decode: impl FnMut(&Row) -> Result<R>) -> Result<Vec<R>>;
//! fn rows<R>(.., decode: fn(&Row) -> Result<R>) -> Result<Rows<R>>;
//! fn get<R>(.., decode: impl FnOnce(&Row) -> Result<R>) -> Result<Option<R>>;
//! ```
//!
//! [`statement_methods!`] writes the methods of a runner, which take any SQL
//! value, and [`query_methods!`] those of a query built on one. Both use the
//! `run`, `Rows` and `QueryBuilder` of the module they are called in. The
//! attributes given for a method are its extra docs, for what only that
//! driver does.

/// Writes `execute`, `all`, `rows` and `get` in an `impl` block of a runner.
macro_rules! statement_methods {
    (@impl [$($async:ident)?] [$($await:tt)*]
     $value:ident, for<$r:lifetime> $row:ty;
     $(#[$execute:meta])* execute;
     $(#[$all:meta])* all;
     $(#[$rows:meta])* rows;
     $(#[$get:meta])* get;
    ) => {
        /// Runs any SQL value, such as a raw [`sql!`](crate::sql) fragment,
        /// and returns the number of rows it changed.
        ///
        /// Prefer the builder's own `.execute()`. This method takes anything
        /// that renders to SQL, so it skips the builder's compile-time checks.
        ///
        $(#[$execute])*
        ///
        /// # Errors
        ///
        /// Returns an error when the database rejects the statement. The error
        /// carries the SQL and its parameters
        /// ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
        pub $($async)? fn execute<'q, T>(&self, query: T) -> drizzle_core::error::Result<u64>
        where
            T: drizzle_core::ToSQL<'q, $value<'q>>,
        {
            run::execute(self, &query.into_sql())$($await)*
        }

        /// Runs any SQL value and collects its rows into `C` (for example
        /// `Vec<R>`).
        ///
        /// Each row is decoded with `R: TryFrom<&Row>`, which the generated
        /// `Select*` models and the types deriving `FromRow` implement. Prefer
        /// the builder's own `.all()`: this method skips its compile-time
        /// scope and `NULL` checks.
        ///
        $(#[$all])*
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails or a row cannot be decoded
        /// into `R`.
        pub $($async)? fn all<'q, T, R, C>(&self, query: T) -> drizzle_core::error::Result<C>
        where
            T: drizzle_core::ToSQL<'q, $value<'q>>,
            R: for<$r> TryFrom<$row, Error: Into<drizzle_core::error::DrizzleError>>,
            C: FromIterator<R>,
        {
            let rows = run::all(self, &query.into_sql(), |row| {
                R::try_from(row).map_err(Into::into)
            })$($await)*?;
            Ok(rows.into_iter().collect())
        }

        /// Runs any SQL value and returns its rows, decoded into `R`.
        ///
        /// Like [`all`](Self::all), this skips the builder's compile-time
        /// checks.
        ///
        $(#[$rows])*
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails. A row that cannot be decoded
        /// into `R` is an error here or when it is read.
        pub $($async)? fn rows<'q, T, R>(&self, query: T) -> drizzle_core::error::Result<Rows<R>>
        where
            T: drizzle_core::ToSQL<'q, $value<'q>>,
            R: for<$r> TryFrom<$row, Error: Into<drizzle_core::error::DrizzleError>>,
        {
            run::rows(self, &query.into_sql(), |row| {
                R::try_from(row).map_err(Into::into)
            })$($await)*
        }

        /// Runs any SQL value and decodes one row into `R`, or returns `None`
        /// when there is none.
        ///
        /// Like [`all`](Self::all), this skips the builder's compile-time
        /// checks.
        ///
        $(#[$get])*
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails or the row cannot be decoded
        /// into `R`.
        pub $($async)? fn get<'q, T, R>(&self, query: T) -> drizzle_core::error::Result<Option<R>>
        where
            T: drizzle_core::ToSQL<'q, $value<'q>>,
            R: for<$r> TryFrom<$row, Error: Into<drizzle_core::error::DrizzleError>>,
        {
            run::get(self, &query.into_sql(), |row| {
                R::try_from(row).map_err(Into::into)
            })$($await)*
        }
    };
    (async $($rest:tt)*) => {
        $crate::builder::run::statement_methods!(@impl [async] [.await] $($rest)*);
    };
    ($($rest:tt)*) => {
        $crate::builder::run::statement_methods!(@impl [] [] $($rest)*);
    };
}
pub(crate) use statement_methods;

/// What `execute` returns: the changed row count, unless the driver says more.
macro_rules! execute_output {
    () => {
        u64
    };
    ($output:ty) => {
        $output
    };
    (@doc) => {
        " With a `RETURNING` clause the statement still runs to completion; its
 returned rows are counted, not decoded (use [`all`](Self::all) to read them).
"
    };
    (@doc $output:ty) => {
        ""
    };
}
pub(crate) use execute_output;

/// Writes `execute`, `all`, `rows` and `get` for a query built on a runner.
macro_rules! query_methods {
    (@impl [$($async:ident)?] [$($await:tt)*]
     $(#[$meta:meta])* impl[$($generics:tt)*] $builder:ident<$($argument:tt),+>,
     for<$r:lifetime> $row:ty $(, execute -> $output:ty)?;
     $(#[$execute:meta])* execute;
     $(#[$all:meta])* all;
     $(#[$rows:meta])* rows;
     $(#[$get:meta])* get;
    ) => {
        $(#[$meta])*
        impl<$($generics)* S, Schema, State, Table, Mk, Rw, Grouped>
            $builder<
                $($argument,)+
                S,
                QueryBuilder<'_, Schema, State, Table, Mk, Rw, Grouped>,
                State,
            >
        {
            /// Runs the statement and returns the number of rows it changed.
            ///
            /// Use it for `INSERT`, `UPDATE`, and `DELETE`.
            #[doc = $crate::builder::run::execute_output!(@doc $($output)?)]
            $(#[$execute])*
            ///
            /// # Errors
            ///
            /// Returns an error when the database rejects the statement, for
            /// example on a constraint violation. The error carries the SQL and
            /// its parameters
            /// ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
            pub $($async)? fn execute(
                self,
            ) -> drizzle_core::error::Result<$crate::builder::run::execute_output!($($output)?)>
            where
                State: drizzle_core::ExecutableState,
            {
                run::execute(self.runner, &self.builder.sql)$($await)*
            }

            /// Runs the query and decodes every row into `R`.
            ///
            /// `R` is usually the generated `Select*` model (for
            /// `select(())`), a tuple matching the selected columns, or a type
            /// deriving `FromRow`.
            ///
            $(#[$all])*
            ///
            /// # Errors
            ///
            /// Returns an error when the query fails or a row cannot be decoded
            /// into `R`. Query errors carry the SQL and its parameters
            /// ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
            ///
            /// # Compile-time checks
            ///
            /// The call does not compile unless:
            ///
            /// - every column the query reads (in `SELECT`, `WHERE`,
            ///   `ORDER BY`, ...) belongs to a table in its `FROM`/`JOIN` list;
            /// - `R` matches the selection: one field per selected column, with
            ///   a compatible type, and `Option<T>` wherever the value can be
            ///   `NULL` (a nullable column, or any column of an outer-joined
            ///   table);
            /// - with `GROUP BY`, or next to an aggregate, each plain column in
            ///   the selection is grouped;
            /// - a raw `sql!` selection carries an explicit result type.
            pub $($async)? fn all<R, Proof>(self) -> drizzle_core::error::Result<Vec<R>>
            where
                State: drizzle_core::ExecutableState,
                for<$r> Mk: drizzle_core::row::DecodeQuery<$row, Rw, R, Grouped, Proof>,
            {
                run::all(self.runner, &self.builder.sql, |row| {
                    <Mk as drizzle_core::row::DecodeSelectedRef<_, R>>::decode(row)
                })$($await)*
            }

            /// Runs the query and returns its rows, decoded into the row type
            /// the query infers from its selection.
            ///
            /// Unlike [`all`](Self::all), you do not pick the row type:
            /// `select(())` yields the table's `Select*` model and a column
            /// tuple yields a tuple.
            ///
            $(#[$rows])*
            ///
            /// # Errors
            ///
            /// Returns an error when the query fails. A row that cannot be
            /// decoded is an error here or when it is read.
            ///
            /// # Compile-time checks
            ///
            /// The same scope and grouping checks as [`all`](Self::all).
            pub $($async)? fn rows<R, Proof>(self) -> drizzle_core::error::Result<Rows<R>>
            where
                Mk: drizzle_core::row::InferRow<Rw, Proof, Row = R>,
                State: drizzle_core::ExecutableState,
                for<$r> Mk: drizzle_core::row::DecodeQuery<$row, Rw, R, Grouped, Proof>,
            {
                run::rows(self.runner, &self.builder.sql, |row| {
                    <Mk as drizzle_core::row::DecodeSelectedRef<_, R>>::decode(row)
                })$($await)*
            }

            /// Runs the query and decodes one row into `R`.
            ///
            /// Returns `None` when no row matches. A query that always returns
            /// one row (only aggregates, with no `GROUP BY`, `HAVING`,
            /// `ORDER BY`, `LIMIT`, `OFFSET` or set operation) returns the row
            /// itself, and fails with
            /// [`DrizzleError::NotFound`](drizzle_core::error::DrizzleError::NotFound)
            /// if the database returns none.
            ///
            $(#[$get])*
            ///
            /// # Errors
            ///
            /// Returns an error when the query fails or the row cannot be
            /// decoded into `R`.
            ///
            /// # Compile-time checks
            ///
            /// The same scope, `NULL`, and grouping checks as
            /// [`all`](Self::all).
            pub $($async)? fn get<R, Proof>(
                self,
            ) -> drizzle_core::error::Result<drizzle_core::row::GetRow<Mk, Grouped, State, R>>
            where
                Mk: drizzle_core::row::QueryRows<Grouped, State>,
                State: drizzle_core::ExecutableState,
                for<$r> Mk: drizzle_core::row::DecodeQuery<$row, Rw, R, Grouped, Proof>,
            {
                let row = run::get(self.runner, &self.builder.sql, |row| {
                    <Mk as drizzle_core::row::DecodeSelectedRef<_, R>>::decode(row)
                })$($await)*?;
                drizzle_core::row::first_row::<Mk, Grouped, State, R>(row)
            }
        }
    };
    (async $($rest:tt)*) => {
        $crate::builder::run::query_methods!(@impl [async] [.await] $($rest)*);
    };
    ($($rest:tt)*) => {
        $crate::builder::run::query_methods!(@impl [] [] $($rest)*);
    };
}
pub(crate) use query_methods;
