//! Toasty ORM benchmark targets, `toasty-pg` and `toasty-turso`, selected by
//! the first CLI argument (or `BENCH_TARGET_ID`).

mod common;
mod pg;
mod turso;

use axum::serve::ListenerExt;
use axum::{Json, Router};
use common::{DynError, env_count, fail};
use std::io::Write as _;

fn main() -> Result<(), DynError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(env_count("BENCH_WORKERS", 1))
        .enable_all()
        .build()?;
    runtime.block_on(serve())
}

async fn serve() -> Result<(), DynError> {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| std::env::var("BENCH_TARGET_ID").unwrap_or_default());
    let seed = std::env::var("BENCH_SEED")
        .ok()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(42);

    match target.as_str() {
        "toasty-pg" => pg::serve(seed).await,
        "toasty-turso" => turso::serve(seed).await,
        other => Err(fail(format!("unsupported toasty target: {other}"))),
    }
}

/// Part of the HTTP contract, but the runner samples CPU itself.
pub async fn stats() -> Json<[f64; 1]> {
    Json([0.0])
}

/// Bind an ephemeral port, disable Nagle on accepted sockets, announce
/// readiness, then serve. Called only after the pool is warm.
pub async fn run_server(app: Router) -> Result<(), DynError> {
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
