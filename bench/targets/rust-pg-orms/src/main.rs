//! SQLx, Diesel and SeaORM PostgreSQL targets.
//!
//! One process serves one ORM, chosen by the first argument. The routes, the
//! response bodies and the pool size are shared; each module writes its queries
//! the way that library documents them.

mod diesel_target;
mod responses;
mod seaorm_target;
mod sqlx_target;

use axum::http::StatusCode;
use axum::routing::get;
use axum::serve::ListenerExt;
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::Command;

const SEED_CUSTOMERS: i32 = 10_000;
const SEED_EMPLOYEES: i32 = 200;
const SEED_ORDERS: i32 = 50_000;
const SEED_SUPPLIERS: i32 = 1_000;
const SEED_PRODUCTS: i32 = 5_000;

type DynError = Box<dyn std::error::Error + Send + Sync>;
/// Rows go to the JSON encoder as typed values, like every Rust target.
type Rows<T> = Result<Json<Vec<T>>, StatusCode>;

fn internal_error<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

/// A positive count from the environment. The runner injects the declared
/// `pool` and `workers` of the target spec this way.
fn env_count(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .filter(|count| *count > 0)
        .unwrap_or(default)
}

#[derive(Debug, Deserialize)]
struct QueryParams {
    id: Option<i32>,
    limit: Option<u32>,
    offset: Option<u32>,
    term: Option<String>,
}

impl QueryParams {
    fn limit(&self) -> i64 {
        i64::from(self.limit.unwrap_or(50))
    }

    fn offset(&self) -> i64 {
        i64::from(self.offset.unwrap_or(0))
    }

    fn id_mod(&self, n: i32) -> i32 {
        self.id.map_or(1, |id| (id - 1).rem_euclid(n) + 1)
    }

    fn pattern(&self) -> String {
        format!("%{}%", self.term.as_deref().unwrap_or_default())
    }
}

/// Mount the benchmark routes of the ORM module that calls it.
macro_rules! routes {
    ($state:expr) => {
        axum::Router::new()
            .route("/customers", axum::routing::get(customers))
            .route("/customer-by-id", axum::routing::get(customer_by_id))
            .route("/employees", axum::routing::get(employees))
            .route("/suppliers", axum::routing::get(suppliers))
            .route("/supplier-by-id", axum::routing::get(supplier_by_id))
            .route("/products", axum::routing::get(products))
            .route(
                "/employee-with-recipient",
                axum::routing::get(employee_with_recipient),
            )
            .route(
                "/product-with-supplier",
                axum::routing::get(product_with_supplier),
            )
            .route(
                "/orders-with-details",
                axum::routing::get(orders_with_details),
            )
            .route(
                "/order-with-details",
                axum::routing::get(order_with_details),
            )
            .route(
                "/order-with-details-and-products",
                axum::routing::get(order_with_details_and_products),
            )
            .route("/search-customer", axum::routing::get(search_customer))
            .route("/search-product", axum::routing::get(search_product))
            .with_state($state)
    };
}
use routes;

fn main() -> Result<(), DynError> {
    let pool_size = env_count("BENCH_POOL_SIZE", 8);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(env_count("BENCH_WORKERS", 1))
        // Diesel blocks one of these threads per query. More threads than
        // connections would only wait on the pool.
        .max_blocking_threads(pool_size)
        .enable_all()
        .build()?;
    runtime.block_on(serve(pool_size))
}

async fn serve(pool_size: usize) -> Result<(), DynError> {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| std::env::var("BENCH_TARGET_ID").unwrap_or_default());
    let seed = std::env::var("BENCH_SEED")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(42);
    let database_url = normalize_database_url();

    seed_postgres(seed)?;

    // Every router opens its whole pool before it returns, so no measured
    // request pays for a connection handshake.
    let app: Router = match target.as_str() {
        "sqlx-pg" => sqlx_target::router(&database_url, pool_size).await?,
        "diesel-pg" => diesel_target::router(&database_url, pool_size)?,
        "seaorm-pg" => seaorm_target::router(database_url, pool_size).await?,
        other => return Err(format!("unsupported rust-pg-orms target: {other}").into()),
    };
    // Readiness probe only; the runner measures CPU from outside the process.
    let app = app.route("/stats", get(|| async { Json([0.0_f64]) }));

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let listener = listener.tap_io(|stream| {
        // Small JSON bodies must not wait on Nagle's algorithm.
        let _ = stream.set_nodelay(true);
    });
    println!("LISTENING port={port}");
    std::io::stdout().flush()?;

    axum::serve(listener, app).await?;
    Ok(())
}

fn normalize_database_url() -> String {
    let raw = std::env::var("DATABASE_URL").unwrap_or_default();
    if raw.trim().is_empty() {
        return "postgres://postgres:postgres@localhost:5432/drizzle_test".to_string();
    }
    if raw.starts_with("postgres://") || raw.starts_with("postgresql://") {
        return raw;
    }

    let mut parts = BTreeMap::new();
    for token in raw.split_whitespace() {
        if let Some((key, value)) = token.split_once('=') {
            parts.insert(key, value);
        }
    }
    let user = parts.get("user").copied().unwrap_or("postgres");
    let password = parts.get("password").copied().unwrap_or("postgres");
    let host = parts.get("host").copied().unwrap_or("localhost");
    let port = parts.get("port").copied().unwrap_or("5432");
    let dbname = parts.get("dbname").copied().unwrap_or("drizzle_test");
    format!("postgres://{user}:{password}@{host}:{port}/{dbname}")
}

fn seed_postgres(seed: u64) -> Result<(), DynError> {
    let seed = seed.to_string();
    let status = if let Ok(runner) = std::env::var("BENCH_RUNNER_BIN") {
        Command::new(runner)
            .args(["seed-postgres", "--seed", &seed])
            .status()?
    } else {
        Command::new("cargo")
            .args([
                "run",
                "-q",
                "--release",
                "-p",
                "bench-runner",
                "--",
                "seed-postgres",
                "--seed",
                &seed,
            ])
            .status()?
    };
    if status.success() {
        Ok(())
    } else {
        Err(format!("bench-runner seed-postgres exited with {status}").into())
    }
}
