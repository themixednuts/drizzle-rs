//! Runs statements on a database handle or a transaction, for the blocking
//! and the async driver, and defines the methods both have in common.

macro_rules! runner {
    ($(#[$meta:meta])* $module:ident, [$($async:ident)?] [$($await:tt)*]) => {
        $(#[$meta])*
        pub(crate) mod $module {
            use drizzle_core::{SQL, error::Result};
            use drizzle_mysql::{MySQLMutationResult, MySQLRow, values::MySQLValue};
            use mysql_common::Row;

            use crate::builder::mysql::driver_common::{QueryOutput, Rows};

            /// A reference to a database handle or a transaction.
            pub(crate) trait Runner: Sized {
                /// Runs SQL written by the caller. Unlike a built query it can
                /// change the session settings decoding relies on, so they are
                /// set again before the next statement.
                $($async)? fn execute_raw(
                    self,
                    query: &SQL<'_, MySQLValue<'_>>,
                ) -> Result<MySQLMutationResult>;

                $($async)? fn execute_rendered(
                    self,
                    query: &SQL<'_, MySQLValue<'_>>,
                ) -> Result<MySQLMutationResult>;

                $($async)? fn query_rendered<'q>(
                    self,
                    query: &SQL<'_, MySQLValue<'q>>,
                ) -> Result<QueryOutput<'q>>;

                /// Reads the first row only.
                $($async)? fn query_first_rendered<'q>(
                    self,
                    query: &SQL<'_, MySQLValue<'q>>,
                ) -> Result<QueryOutput<'q>>;
            }

            /// Runs a statement and returns what the server's OK packet says.
            pub(crate) $($async)? fn execute(
                runner: impl Runner,
                query: &SQL<'_, MySQLValue<'_>>,
            ) -> Result<MySQLMutationResult> {
                runner.execute_rendered(query)$($await)*
            }

            /// Runs a query and decodes every row.
            pub(crate) $($async)? fn all<R>(
                runner: impl Runner,
                query: &SQL<'_, MySQLValue<'_>>,
                decode: impl for<'r> FnMut(&'r MySQLRow<'r, Row>) -> Result<R>,
            ) -> Result<Vec<R>> {
                runner.query_rendered(query)$($await)*?.decode_all(decode)
            }

            /// Runs a query and hands out its rows, decoded as they are read.
            pub(crate) $($async)? fn rows<R>(
                runner: impl Runner,
                query: &SQL<'_, MySQLValue<'_>>,
                decode: fn(&MySQLRow<'_, Row>) -> Result<R>,
            ) -> Result<Rows<R>> {
                Ok(runner.query_rendered(query)$($await)*?.rows(decode))
            }

            /// Runs a query and decodes its first row.
            pub(crate) $($async)? fn get<R>(
                runner: impl Runner,
                query: &SQL<'_, MySQLValue<'_>>,
                decode: impl for<'r> FnOnce(&'r MySQLRow<'r, Row>) -> Result<R>,
            ) -> Result<Option<R>> {
                runner
                    .query_first_rendered(query)$($await)*?
                    .decode_first(decode)
            }
        }
    };
}

runner!(
    #[cfg(feature = "mysql-sync")]
    blocking, [] []
);
runner!(
    #[cfg(feature = "mysql-async")]
    awaited, [async] [.await]
);

/// Writes `execute`, `all`, `rows` and `get`, which take any SQL value, for a
/// database handle or a transaction.
macro_rules! statement_methods {
    ([$($async:ident)?] [$($await:tt)*] [$($mutable:tt)?]) => {
        /// Runs any SQL value, such as a raw [`sql!`](crate::sql) fragment,
        /// through the binary protocol.
        ///
        /// Returns the affected-row count and the last insert id from the
        /// server's OK packet. Prefer the builder's own `.execute()`: this
        /// method skips its compile-time checks.
        ///
        /// # Errors
        ///
        /// Returns an error when the server rejects the statement. The error
        /// carries the SQL and its parameters
        /// ([`DrizzleError::QueryFailed`](drizzle_core::error::DrizzleError::QueryFailed)).
        pub $($async)? fn execute<'q, T>(
            &$($mutable)? self,
            query: T,
        ) -> drizzle_core::error::Result<drizzle_mysql::MySQLMutationResult>
        where
            T: drizzle_core::ToSQL<'q, drizzle_mysql::values::MySQLValue<'q>>,
        {
            run::Runner::execute_raw(self, &query.into_sql())$($await)*
        }

        /// Runs any SQL value and collects its rows into `C` (for example
        /// `Vec<R>`).
        ///
        /// `R` is a generated `Select*` model, a type deriving `FromRow`, a
        /// tuple, or a single value. Prefer the builder's own `.all()`: this
        /// method skips its compile-time scope and `NULL` checks.
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails or a row cannot be decoded
        /// into `R`.
        pub $($async)? fn all<'q, T, R, C>(
            &$($mutable)? self,
            query: T,
        ) -> drizzle_core::error::Result<C>
        where
            T: drizzle_core::ToSQL<'q, drizzle_mysql::values::MySQLValue<'q>>,
            R: for<'r> drizzle_core::row::FromDrizzleRow<
                drizzle_mysql::MySQLRow<'r, mysql_common::Row>,
            >,
            C: FromIterator<R>,
        {
            let rows = run::all(self, &query.into_sql(), |row| R::from_row(row))$($await)*?;
            Ok(rows.into_iter().collect())
        }

        /// Runs any SQL value and returns its rows, decoded into `R`.
        ///
        /// Every row is fetched before this returns, and decoded when it is
        /// read. Like [`all`](Self::all), this skips the builder's
        /// compile-time checks.
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails. Reading a row that cannot be
        /// decoded into `R` is an error too.
        pub $($async)? fn rows<'q, T, R>(
            &$($mutable)? self,
            query: T,
        ) -> drizzle_core::error::Result<Rows<R>>
        where
            T: drizzle_core::ToSQL<'q, drizzle_mysql::values::MySQLValue<'q>>,
            R: for<'r> drizzle_core::row::FromDrizzleRow<
                drizzle_mysql::MySQLRow<'r, mysql_common::Row>,
            >,
        {
            run::rows(self, &query.into_sql(), |row| R::from_row(row))$($await)*
        }

        /// Runs any SQL value and decodes its first row into `R`, or returns
        /// `None` when there is none.
        ///
        /// Rows after the first are ignored; add `.limit(1)` to a query that
        /// could match many. Like [`all`](Self::all), this skips the builder's
        /// compile-time checks.
        ///
        /// # Errors
        ///
        /// Returns an error when the query fails or the row cannot be decoded
        /// into `R`.
        pub $($async)? fn get<'q, T, R>(
            &$($mutable)? self,
            query: T,
        ) -> drizzle_core::error::Result<Option<R>>
        where
            T: drizzle_core::ToSQL<'q, drizzle_mysql::values::MySQLValue<'q>>,
            R: for<'r> drizzle_core::row::FromDrizzleRow<
                drizzle_mysql::MySQLRow<'r, mysql_common::Row>,
            >,
        {
            run::get(self, &query.into_sql(), |row| R::from_row(row))$($await)*
        }
    };
}
pub(crate) use statement_methods;
