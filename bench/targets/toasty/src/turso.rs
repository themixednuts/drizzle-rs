//! toasty over a file-backed turso database, seeded by the benchmark runner
//! with the same rows the built-in turso targets serve.

use toasty::stmt::{Expr, Path};

/// The SQLite schema stores dates as epoch integers.
type Date = i64;

include!("catalog.rs");

/// SQLite has no `ILIKE`; its `LIKE` already ignores ASCII case.
fn contains<M>(column: Path<M, String>, pattern: String) -> Expr<bool> {
    column.like(pattern)
}

/// The read tuning of the built-in turso targets, `apply_read_tuning` in
/// `bench/runner/src/load/sqlite/turso_driver.rs`.
const READ_PRAGMAS: [&str; 2] = ["PRAGMA temp_store = MEMORY", "PRAGMA cache_size = -65536"];

pub async fn serve(seed: u64) -> Result<(), DynError> {
    // Dropping the directory would delete the database, so it lives until the
    // server stops.
    let dir = tempfile::Builder::new()
        .prefix("drizzle-bench-toasty-")
        .tempdir()?;
    let path = dir.path().join("bench.sqlite3");
    crate::common::run_seeder("seed-turso", seed, Some(&path))?;

    let pool_size = crate::common::env_count("BENCH_POOL_SIZE", 4);
    let db = Db::builder()
        .models(models())
        .max_pool_size(pool_size)
        .build(toasty_driver_turso::Turso::file(&path))
        .await?;
    for conn in &mut open_pool(&db, pool_size).await? {
        for pragma in READ_PRAGMAS {
            toasty::sql::query(pragma).exec(conn).await?;
        }
    }

    crate::run_server(router(db)).await
}
