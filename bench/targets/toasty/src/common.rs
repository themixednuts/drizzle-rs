//! Environment, request parameters and seeding shared by both backends.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

pub type DynError = Box<dyn std::error::Error + Send + Sync>;

pub fn fail(msg: impl Into<String>) -> DynError {
    msg.into().into()
}

/// A positive count from the environment. The benchmark runner sets
/// `BENCH_WORKERS` and `BENCH_POOL_SIZE` from the target spec.
pub fn env_count(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse().ok())
        .filter(|count| *count > 0)
        .unwrap_or(default)
}

#[derive(Debug, Deserialize)]
pub struct QueryParams {
    pub id: Option<i32>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub term: Option<String>,
}

impl QueryParams {
    pub fn limit_or(&self, default: usize) -> usize {
        self.limit.unwrap_or(default)
    }

    pub fn offset(&self) -> usize {
        self.offset.unwrap_or(0)
    }

    pub fn id_mod(&self, n: i32) -> i32 {
        self.id.map(|i| (i - 1).rem_euclid(n) + 1).unwrap_or(1)
    }

    pub fn pattern(&self) -> String {
        format!("%{}%", self.term.as_deref().unwrap_or_default())
    }
}

pub fn database_url() -> String {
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

/// Shell out to the benchmark runner's seeder, so the rows are the ones every
/// other target serves.
pub fn run_seeder(subcommand: &str, seed: u64, db: Option<&Path>) -> Result<(), DynError> {
    let mut command = match std::env::var_os("BENCH_RUNNER_BIN") {
        Some(runner) => Command::new(runner),
        None => {
            let mut cargo = Command::new("cargo");
            cargo.args(["run", "-q", "--release", "-p", "bench-runner", "--"]);
            cargo
        }
    };
    command.args([subcommand, "--seed", &seed.to_string()]);
    if let Some(db) = db {
        command.arg("--db").arg(db);
    }
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(fail(format!(
            "bench-runner {subcommand} exited with {status}"
        )))
    }
}
