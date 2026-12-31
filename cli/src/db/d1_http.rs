//! Cloudflare D1 over its REST API
//! (`https://api.cloudflare.com/client/v4/accounts/{account}/d1/database/{db}/query`),
//! with the requests drizzle-kit's `d1-http` driver sends.
//!
//! A tracking table in drizzle-kit's older format, without a `name` column, is not
//! upgraded here. Upgrade it with `wrangler d1 execute` first.

use serde::{Deserialize, Serialize};

use crate::error::CliError;
use drizzle_migrations::Migrations;

use super::{AppliedMigrationRecord, MigrationResult};

#[derive(Serialize)]
struct Request<'a> {
    sql: &'a str,
    #[serde(skip_serializing_if = "<[serde_json::Value]>::is_empty")]
    params: &'a [serde_json::Value],
}

/// The body of a response: `result` when `success` is `true`, else `errors`.
#[derive(Deserialize, Debug)]
struct Response {
    success: bool,
    #[serde(default)]
    result: Vec<ResultEntry>,
    #[serde(default)]
    errors: Vec<ApiError>,
}

#[derive(Deserialize, Debug)]
struct ResultEntry {
    #[serde(default)]
    results: Option<Rows>,
}

/// D1 answers with objects or with arrays, and may use either when a query
/// returns no rows.
#[derive(Deserialize, Debug)]
#[serde(untagged)]
enum Rows {
    /// `/query` endpoint: `[{col: val, ...}, ...]`
    Objects(Vec<serde_json::Map<String, serde_json::Value>>),
    /// `/raw` endpoint: `{columns: [...], rows: [[...], ...]}`
    Values {
        #[allow(dead_code)]
        columns: Vec<String>,
        rows: Vec<Vec<serde_json::Value>>,
    },
}

#[derive(Deserialize, Debug)]
struct ApiError {
    code: i64,
    message: String,
}

/// An HTTP client for one D1 database.
pub(super) struct D1HttpClient {
    http: reqwest::Client,
    /// `https://api.cloudflare.com/client/v4/accounts/{account}/d1/database/{db}`
    base_url: String,
    /// Pre-formatted `Bearer <token>` header value.
    auth_header: String,
}

impl D1HttpClient {
    pub fn new(account_id: &str, database_id: &str, token: &str) -> Result<Self, CliError> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("drizzle-cli/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| {
                CliError::ConnectionError(format!("Failed to build reqwest client: {e}"))
            })?;

        Ok(Self {
            http,
            base_url: format!(
                "https://api.cloudflare.com/client/v4/accounts/{account_id}/d1/database/{database_id}"
            ),
            auth_header: format!("Bearer {token}"),
        })
    }

    /// Posts `{sql, params}` and returns the parsed body, or D1's error.
    async fn post(
        &self,
        path: &str,
        sql: &str,
        params: &[serde_json::Value],
    ) -> Result<Response, CliError> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .http
            .post(&url)
            .header(reqwest::header::AUTHORIZATION, &self.auth_header)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&Request { sql, params })
            .send()
            .await
            .map_err(|e| CliError::ConnectionError(format!("D1 HTTP request failed: {e}")))?;

        let status = resp.status();
        // D1 returns JSON even on 4xx/5xx. Read body regardless and surface the
        // API-level error if present; fall back to the HTTP status otherwise.
        let text = resp
            .text()
            .await
            .map_err(|e| CliError::Other(format!("D1 response read failed ({status}): {e}")))?;

        let body: Response = serde_json::from_str(&text).map_err(|e| {
            CliError::Other(format!(
                "D1 response parse failed ({status}): {e}\nbody: {text}"
            ))
        })?;

        if !body.success {
            let msg = if body.errors.is_empty() {
                format!("HTTP {status}")
            } else {
                body.errors
                    .iter()
                    .map(|e| format!("{}: {}", e.code, e.message))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            return Err(CliError::MigrationError(format!("D1 API error: {msg}")));
        }

        Ok(body)
    }

    /// Runs one statement and returns its rows as objects.
    pub async fn query(
        &self,
        sql: &str,
        params: &[serde_json::Value],
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, CliError> {
        let body = self.post("/query", sql, params).await?;
        Ok(extract_row_objects(body))
    }

    /// Runs one statement and discards its rows.
    pub async fn run(&self, sql: &str) -> Result<(), CliError> {
        self.post("/query", sql, &[]).await?;
        Ok(())
    }

    /// Runs the statements as one request, joined with `; `. D1 applies such a
    /// request atomically, which is the closest thing to a transaction here.
    pub async fn batch(&self, statements: &[&str]) -> Result<(), CliError> {
        let joined = statements
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        if joined.is_empty() {
            return Ok(());
        }
        self.post("/query", &joined, &[]).await?;
        Ok(())
    }
}

/// The rows of every result, as objects.
fn extract_row_objects(body: Response) -> Vec<serde_json::Map<String, serde_json::Value>> {
    let mut out = Vec::new();
    for entry in body.result {
        match entry.results {
            Some(Rows::Objects(rows)) => out.extend(rows),
            Some(Rows::Values { rows, columns }) => {
                for row in rows {
                    let mut map = serde_json::Map::new();
                    for (col, val) in columns.iter().zip(row) {
                        map.insert(col.clone(), val);
                    }
                    out.push(map);
                }
            }
            None => {}
        }
    }
    out
}

fn rt() -> Result<tokio::runtime::Runtime, CliError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| CliError::Other(format!("Failed to create async runtime: {e}")))
}

fn client(account_id: &str, database_id: &str, token: &str) -> Result<D1HttpClient, CliError> {
    D1HttpClient::new(account_id, database_id, token)
}

pub(super) fn inspect_migrations(
    set: &Migrations,
    account_id: &str,
    database_id: &str,
    token: &str,
) -> Result<super::MigrationPlan, CliError> {
    let rt = rt()?;
    rt.block_on(async {
        let c = client(account_id, database_id, token)?;
        let applied_before_table_write = applied_names_before_tracking_table_write(&c, set).await?;
        super::reject_sqlite_foreign_key_suspension(
            set.pending(&applied_before_table_write),
            "D1 HTTP",
        )?;
        // Read-only: a missing tracking table means nothing has run.
        let applied = if tracking_table_exists(&c, set).await? {
            query_applied_records(&c, set).await?
        } else {
            Vec::new()
        };
        super::build_migration_plan(set, &applied)
    })
}

pub(super) fn run_migrations(
    set: &Migrations,
    account_id: &str,
    database_id: &str,
    token: &str,
    repair: bool,
) -> Result<MigrationResult, CliError> {
    let _ = repair;
    let rt = rt()?;
    rt.block_on(async {
        let c = client(account_id, database_id, token)?;
        let applied_before_table_write = applied_names_before_tracking_table_write(&c, set).await?;
        super::reject_sqlite_foreign_key_suspension(
            set.pending(&applied_before_table_write),
            "D1 HTTP",
        )?;
        ensure_tracking_table(&c, set).await?;

        // This path never leaves a dirty row, since each migration is one atomic
        // request, but another runner may have. `--repair` does not work here:
        // this client cannot introspect.
        let repaired: Vec<String> = Vec::new();
        let dirty = query_dirty_names(&c, set).await?;
        if let Some(error) = set.interrupted_migration_error(&dirty) {
            return Err(CliError::MigrationError(error.to_string()));
        }

        let applied_names = query_applied_names(&c, set).await?;
        let pending: Vec<_> = set.pending(&applied_names).collect();
        if pending.is_empty() {
            return Ok(MigrationResult {
                applied_count: 0,
                applied_migrations: vec![],
                repaired_migrations: repaired,
            });
        }
        super::reject_sqlite_foreign_key_suspension(pending.iter().copied(), "D1 HTTP")?;

        // One request per migration, with its tracking row, so a failure keeps the
        // migrations before it.
        let mut applied_hashes = Vec::new();
        for migration in &pending {
            let mut stmts: Vec<&str> = migration
                .statements()
                .iter()
                .map(std::string::String::as_str)
                .filter(|s| !s.trim().is_empty())
                .collect();
            let record_sql = set.record_migration_sql(migration);
            stmts.push(&record_sql);

            c.batch(&stmts).await.map_err(|e| match e {
                CliError::MigrationError(inner) => CliError::MigrationError(format!(
                    "Migration '{}' failed: {}",
                    migration.hash(),
                    inner
                )),
                other => other,
            })?;

            applied_hashes.push(migration.hash().to_string());
        }

        Ok(MigrationResult {
            applied_count: applied_hashes.len(),
            applied_migrations: applied_hashes,
            repaired_migrations: repaired,
        })
    })
}

pub(super) fn execute_statements(
    account_id: &str,
    database_id: &str,
    token: &str,
    statements: &[String],
) -> Result<(), CliError> {
    let rt = rt()?;
    let operation =
        drizzle_migrations::Migration::with_hash("d1_http_push", "", 0, statements.to_vec());
    super::reject_sqlite_foreign_key_suspension([&operation], "D1 HTTP")?;
    rt.block_on(async {
        let c = client(account_id, database_id, token)?;
        let refs: Vec<&str> = statements.iter().map(String::as_str).collect();
        c.batch(&refs).await
    })
}

/// Runs queries that each return one integer (push's data-loss counts).
pub(super) fn query_counts(
    account_id: &str,
    database_id: &str,
    token: &str,
    queries: &[String],
) -> Result<Vec<i64>, CliError> {
    rt()?.block_on(async {
        let c = client(account_id, database_id, token)?;
        let mut counts = Vec::with_capacity(queries.len());
        for query in queries {
            let count = c
                .query(query, &[])
                .await?
                .into_iter()
                .next()
                .and_then(|row| row.into_iter().next())
                .and_then(|(_, value)| value.as_i64())
                .ok_or_else(|| {
                    CliError::MigrationError(format!("D1 count query returned no integer\n{query}"))
                })?;
            counts.push(count);
        }
        Ok(counts)
    })
}

async fn applied_names_before_tracking_table_write(
    client: &D1HttpClient,
    set: &Migrations,
) -> Result<Vec<String>, CliError> {
    let table_name = set.table_name().replace('\'', "''");
    let rows = client
        .query(
            &format!("SELECT name FROM pragma_table_info('{}')", table_name),
            &[],
        )
        .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    if !rows.iter().any(|row| {
        row.get("name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| name == "name")
    }) {
        return Err(CliError::MigrationError(
            "D1 HTTP cannot upgrade a legacy migration tracking table; run the documented wrangler upgrade first"
                .into(),
        ));
    }
    query_applied_names(client, set).await
}

pub(super) fn init_metadata(
    set: &Migrations,
    account_id: &str,
    database_id: &str,
    token: &str,
) -> Result<(), CliError> {
    let rt = rt()?;
    rt.block_on(async {
        let c = client(account_id, database_id, token)?;
        ensure_tracking_table(&c, set).await?;

        let applied_names = query_applied_names(&c, set).await?;
        super::validate_init_metadata(&applied_names, set)?;

        let Some(first) = set.all().first() else {
            return Ok(());
        };

        c.run(&set.record_migration_sql(first)).await?;
        Ok(())
    })
}

/// Whether the tracking table exists.
async fn tracking_table_exists(c: &D1HttpClient, set: &Migrations) -> Result<bool, CliError> {
    let table_name = set.table_name().replace('\'', "''");
    let rows = c
        .query(
            &format!("SELECT name FROM pragma_table_info('{table_name}')"),
            &[],
        )
        .await?;
    Ok(!rows.is_empty())
}

async fn ensure_tracking_table(c: &D1HttpClient, set: &Migrations) -> Result<(), CliError> {
    c.run(&set.create_table_sql()).await
}

/// Names of migrations recorded as started but never finished.
async fn query_dirty_names(c: &D1HttpClient, set: &Migrations) -> Result<Vec<String>, CliError> {
    let rows = c.query(&set.dirty_names_sql(), &[]).await?;
    Ok(rows
        .into_iter()
        .filter_map(|mut row| {
            row.remove("name")
                .and_then(|v| v.as_str().map(String::from))
        })
        .collect())
}

async fn query_applied_names(c: &D1HttpClient, set: &Migrations) -> Result<Vec<String>, CliError> {
    // D1 returns an API error if the table doesn't exist; we just ensured it,
    // so surface errors normally here.
    let rows = c.query(&set.applied_names_sql(), &[]).await?;
    Ok(rows
        .into_iter()
        .filter_map(|mut row| {
            row.remove("name")
                .and_then(|v| v.as_str().map(String::from))
        })
        .collect())
}

async fn query_applied_records(
    c: &D1HttpClient,
    set: &Migrations,
) -> Result<Vec<AppliedMigrationRecord>, CliError> {
    let sql = set.applied_records_sql();
    let rows = c.query(&sql, &[]).await?;
    Ok(rows
        .into_iter()
        .filter_map(|mut row| {
            let hash = row.remove("hash")?.as_str()?.to_string();
            let name = row.remove("name")?.as_str()?.to_string();
            // D1 returns the boolean expression as 0/1.
            let dirty = row
                .remove("dirty")
                .and_then(|value| value.as_i64())
                .unwrap_or(0)
                != 0;
            Some(AppliedMigrationRecord { hash, name, dirty })
        })
        .collect())
}
