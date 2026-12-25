#![cfg(feature = "postgres")]

#[cfg(feature = "postgres-sync")]
pub mod postgres_sync;

// `hyperdrive` is the same driver on a different dialer — it compiles this
// module verbatim and only adds `hyperdrive::connect`.
#[cfg(any(feature = "tokio-postgres", feature = "hyperdrive"))]
pub mod tokio_postgres;

/// Cloudflare Hyperdrive connector for the [`tokio_postgres`] driver.
#[cfg(all(feature = "hyperdrive", target_arch = "wasm32"))]
pub mod hyperdrive;

#[cfg(feature = "aws-data-api")]
pub mod aws_data_api;

#[cfg(any(
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive"
))]
pub mod bulk;
pub mod common;
#[cfg(any(
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive"
))]
mod migration;
pub mod prepared_common;
pub mod rows;
#[cfg(any(
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive",
    feature = "aws-data-api"
))]
pub(crate) mod run;

#[cfg(all(
    feature = "query",
    any(
        feature = "postgres-sync",
        feature = "tokio-postgres",
        feature = "hyperdrive"
    )
))]
mod positional_row {
    use std::borrow::Cow;

    use crate::builder::relational::{PositionalRow, TryIntoSelect};
    use drizzle_postgres::Row;

    // Positional rows: base columns decode via `TryFrom<&Row>` by index.
    #[cfg(feature = "postgres-sync")]
    impl super::common::QueryRowFormat for postgres::Client {}

    #[cfg(any(feature = "tokio-postgres", feature = "hyperdrive"))]
    impl super::common::QueryRowFormat for tokio_postgres::Client {}

    impl PositionalRow for Row {
        fn json(&self, index: usize) -> drizzle_core::error::Result<Option<Cow<'_, str>>> {
            let text: Option<&str> = self.try_get(index)?;
            Ok(text.map(Cow::Borrowed))
        }
    }

    impl TryIntoSelect for Row {}
}
