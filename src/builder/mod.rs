#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
pub(crate) mod attached;

#[cfg(all(
    feature = "query",
    any(feature = "sqlite", feature = "postgres", feature = "mysql")
))]
pub(crate) mod relational;

#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
pub mod prepared;

#[cfg(any(
    feature = "rusqlite",
    feature = "libsql",
    feature = "turso",
    all(feature = "d1", target_arch = "wasm32"),
    all(feature = "durable", target_arch = "wasm32"),
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive",
    feature = "aws-data-api",
    feature = "mysql-sync",
    feature = "mysql-async"
))]
pub(crate) mod run;

#[cfg(feature = "sqlite")]
pub mod sqlite;

#[cfg(feature = "postgres")]
pub mod postgres;

#[cfg(feature = "mysql")]
pub mod mysql;

/// The select marker of `select(count(()))`, the query a database handle's
/// `count(source)` starts.
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
pub(crate) type CountMarker<'q, V> = drizzle_core::SelectCols<(
    drizzle_core::expr::SQLExpr<
        'q,
        V,
        <<V as drizzle_core::SQLParam>::DialectMarker as drizzle_core::dialect::DialectTypes>::BigInt,
        drizzle_core::expr::NonNull,
        drizzle_core::expr::Agg,
        drizzle_core::scope::Aggregated<drizzle_core::scope::ScopeOnly<()>>,
    >,
)>;

/// The statements of a handle's `create()`.
#[cfg(any(
    feature = "rusqlite",
    feature = "libsql",
    feature = "turso",
    all(feature = "d1", target_arch = "wasm32"),
    all(feature = "durable", target_arch = "wasm32"),
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive",
    feature = "aws-data-api",
    feature = "mysql-sync",
    feature = "mysql-async"
))]
pub(crate) fn create_statements<Schema: drizzle_migrations::Schema>()
-> drizzle_core::error::Result<Vec<String>> {
    Schema::default()
        .create_statements()
        .map_err(|error| drizzle_core::error::DrizzleError::Statement(error.to_string().into()))
}

/// Fails a push whose drops would lose rows, as drizzle-kit's push stops to
/// ask before them. `lost` pairs each drop with the rows it holds.
#[cfg(any(
    feature = "rusqlite",
    feature = "libsql",
    feature = "turso",
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive",
    feature = "mysql-sync",
    feature = "mysql-async"
))]
pub(crate) fn refuse_data_loss(
    lost: &[(drizzle_migrations::DataLoss, i64)],
) -> drizzle_core::error::Result<()> {
    let lost: Vec<String> = lost
        .iter()
        .filter(|(_, rows)| *rows > 0)
        .map(|(drop, rows)| format!("{drop} holds {rows} row(s)"))
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    Err(drizzle_core::error::DrizzleError::Other(
        format!(
            "push would drop data, so nothing was applied: {}. Move or delete that data \
             first, or run `drizzle push`, which asks before dropping it.",
            lost.join("; ")
        )
        .into(),
    ))
}
