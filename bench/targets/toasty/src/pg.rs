//! toasty over PostgreSQL. The benchmark runner creates and seeds the tables;
//! toasty never issues DDL.

use jiff::civil::Date;
use toasty::stmt::{Expr, Path};

include!("catalog.rs");

fn contains<M>(column: Path<M, String>, pattern: String) -> Expr<bool> {
    column.ilike(pattern)
}

pub async fn serve(seed: u64) -> Result<(), DynError> {
    crate::common::run_seeder("seed-postgres", seed, None)?;

    let pool_size = crate::common::env_count("BENCH_POOL_SIZE", 8);
    let db = Db::builder()
        .models(models())
        .max_pool_size(pool_size)
        .connect(&crate::common::database_url())
        .await?;
    drop(open_pool(&db, pool_size).await?);

    crate::run_server(router(db)).await
}
