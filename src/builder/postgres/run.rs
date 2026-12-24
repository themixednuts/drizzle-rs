//! Runs statements on a database handle or a transaction, for the blocking
//! and the async drivers.

use drizzle_core::{SQL, dialect::ParamStyle};
use drizzle_postgres::values::PostgresValue;
use smallvec::SmallVec;

fn render<'q, 'v>(
    query: &'q SQL<'_, PostgresValue<'v>>,
    style: ParamStyle,
) -> (String, SmallVec<[&'q PostgresValue<'v>; 8]>) {
    let (sql, params) = query.build_with(style);
    drizzle_core::drizzle_trace_query!(&sql, params.len());
    (sql, params)
}

macro_rules! runner {
    ($(#[$meta:meta])* $module:ident, [$($async:ident)?] [$($await:tt)*]) => {
        $(#[$meta])*
        pub(crate) mod $module {
            use drizzle_core::{SQL, dialect::ParamStyle, error::Result};
            use drizzle_postgres::values::PostgresValue;

            use super::render;
            use crate::builder::postgres::rows::DecodeRows;

            /// Sends rendered statements to the server. An error carries the
            /// statement and its parameters.
            pub(crate) trait Runner {
                type Row;

                const PARAM_STYLE: ParamStyle = ParamStyle::DollarNumbered;

                $($async)? fn run_execute(
                    &self,
                    sql: &str,
                    params: &[&PostgresValue<'_>],
                ) -> Result<u64>;

                $($async)? fn run_query(
                    &self,
                    sql: &str,
                    params: &[&PostgresValue<'_>],
                ) -> Result<Vec<Self::Row>>;

                $($async)? fn run_query_opt(
                    &self,
                    sql: &str,
                    params: &[&PostgresValue<'_>],
                ) -> Result<Option<Self::Row>>;
            }

            /// Runs a statement and returns the number of rows it changed.
            pub(crate) $($async)? fn execute<Run: Runner>(
                runner: &Run,
                query: &SQL<'_, PostgresValue<'_>>,
            ) -> Result<u64> {
                let (sql, params) = render(query, Run::PARAM_STYLE);
                runner.run_execute(&sql, &params)$($await)*
            }

            /// Runs a query and decodes every row.
            pub(crate) $($async)? fn all<Run: Runner, R>(
                runner: &Run,
                query: &SQL<'_, PostgresValue<'_>>,
                decode: impl FnMut(&Run::Row) -> Result<R>,
            ) -> Result<Vec<R>> {
                let (sql, params) = render(query, Run::PARAM_STYLE);
                let rows = runner.run_query(&sql, &params)$($await)*?;
                rows.iter().map(decode).collect()
            }

            /// Runs a query and hands out its rows, decoded as they are read.
            pub(crate) $($async)? fn rows<Run: Runner, R>(
                runner: &Run,
                query: &SQL<'_, PostgresValue<'_>>,
                decode: fn(&Run::Row) -> Result<R>,
            ) -> Result<DecodeRows<Run::Row, R>> {
                let (sql, params) = render(query, Run::PARAM_STYLE);
                let rows = runner.run_query(&sql, &params)$($await)*?;
                Ok(DecodeRows::new(rows, decode))
            }

            /// Runs a query and decodes its row.
            pub(crate) $($async)? fn get<Run: Runner, R>(
                runner: &Run,
                query: &SQL<'_, PostgresValue<'_>>,
                decode: impl FnOnce(&Run::Row) -> Result<R>,
            ) -> Result<Option<R>> {
                let (sql, params) = render(query, Run::PARAM_STYLE);
                let row = runner.run_query_opt(&sql, &params)$($await)*?;
                row.as_ref().map(decode).transpose()
            }
        }
    };
}

runner!(
    #[cfg(feature = "postgres-sync")]
    blocking, [] []
);
runner!(
    #[cfg(any(
        feature = "tokio-postgres",
        feature = "hyperdrive",
        feature = "aws-data-api"
    ))]
    awaited, [async] [.await]
);
