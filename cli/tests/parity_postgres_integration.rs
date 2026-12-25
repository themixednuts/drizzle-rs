#![cfg(feature = "postgres-sync")]

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::PredicateBooleanExt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::tempdir;

fn pg_url() -> String {
    std::env::var("DRIZZLE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/drizzle_test".to_string())
}

fn pg_client() -> postgres::Client {
    postgres::Client::connect(&pg_url(), postgres::NoTls).unwrap_or_else(|e| {
        panic!(
            "failed to connect to postgres for integration test: {e}. \
             Start test DB (e.g. `docker compose up -d postgres`) or set DRIZZLE_TEST_DATABASE_URL"
        )
    })
}

fn first_migration_dir(out_dir: &Path) -> PathBuf {
    fs::read_dir(out_dir)
        .expect("read output dir")
        .filter_map(|e| e.ok())
        .find_map(|entry| {
            let ty = entry.file_type().ok()?;
            let name = entry.file_name();
            if ty.is_dir() && name.to_string_lossy() != "meta" {
                Some(entry.path())
            } else {
                None
            }
        })
        .expect("expected migration folder")
}

fn unique_suffix() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos() as u64;
    base ^ COUNTER.fetch_add(1, Ordering::Relaxed)
}

fn lock_database() -> MutexGuard<'static, ()> {
    static DATABASE_LOCK: Mutex<()> = Mutex::new(());
    DATABASE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn push_explain_schema_filters_cli_override_config() {
    let _database = lock_database();
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    let cfg_path = root.join("drizzle.config.toml");
    let schema_path = root.join("schema.rs");

    fs::write(
        &schema_path,
        r#"
#[PostgresTable(schema = "public")]
pub struct PublicUsers {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable(schema = "app")]
pub struct AppEvents {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable(schema = "app")]
pub struct AppTemp {
    #[column(primary)]
    pub id: i32,
}
"#,
    )
    .expect("write schema");

    fs::write(
        &cfg_path,
        format!(
            r#"
dialect = "postgresql"
schema = '{schema}'
schemaFilter = ["public"]
tablesFilter = ["public_users"]

[dbCredentials]
url = '{url}'
"#,
            schema = schema_path.to_string_lossy(),
            url = pg_url(),
        ),
    )
    .expect("write config");

    cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args([
            "--config",
            &cfg_path.to_string_lossy(),
            "push",
            "--explain",
            "--schemaFilters",
            "app",
            "--tablesFilter",
            "app_*,!app_temp",
        ])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("CREATE SCHEMA \"app\"")
                .and(predicates::str::contains("\"app_events\""))
                .and(predicates::str::contains("app_temp").not())
                .and(predicates::str::contains("public_users").not()),
        );
}

#[test]
fn push_explain_defaults_to_public_schema_filter_for_postgres() {
    let _database = lock_database();
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    let cfg_path = root.join("drizzle.config.toml");
    let schema_path = root.join("schema.rs");

    fs::write(
        &schema_path,
        r#"
#[PostgresTable(schema = "public")]
pub struct PublicUsers {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable(schema = "app")]
pub struct AppEvents {
    #[column(primary)]
    pub id: i32,
}
"#,
    )
    .expect("write schema");

    fs::write(
        &cfg_path,
        format!(
            r#"
dialect = "postgresql"
schema = '{schema}'

[dbCredentials]
url = '{url}'
"#,
            schema = schema_path.to_string_lossy(),
            url = pg_url(),
        ),
    )
    .expect("write config");

    cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args(["--config", &cfg_path.to_string_lossy(), "push", "--explain"])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("\"public_users\"")
                .and(predicates::str::contains("app_events").not())
                .and(predicates::str::contains("CREATE SCHEMA \"app\"").not()),
        );
}

#[test]
fn push_explain_extensions_filter_excludes_postgis_like_objects() {
    let _database = lock_database();
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    let cfg_path = root.join("drizzle.config.toml");
    let schema_path = root.join("schema.rs");

    fs::write(
        &schema_path,
        r#"
#[PostgresTable(schema = "topology")]
pub struct TopologyLayer {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable(name = "spatial_ref_sys")]
pub struct SpatialRefSys {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable]
pub struct Users {
    #[column(primary)]
    pub id: i32,
}
"#,
    )
    .expect("write schema");

    fs::write(
        &cfg_path,
        format!(
            r#"
dialect = "postgresql"
schema = '{schema}'

[dbCredentials]
url = '{url}'
"#,
            schema = schema_path.to_string_lossy(),
            url = pg_url(),
        ),
    )
    .expect("write config");

    cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args([
            "--config",
            &cfg_path.to_string_lossy(),
            "push",
            "--explain",
            "--extensionsFilters",
            "postgis",
        ])
        .assert()
        .success()
        .stdout(
            predicates::str::contains("\"users\"")
                .and(predicates::str::contains("spatial_ref_sys").not())
                .and(predicates::str::contains("topology").not()),
        );
}

#[test]
fn pull_postgres_applies_schema_table_filters_casing_and_breakpoints() {
    let _database = lock_database();
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    let cfg_path = root.join("drizzle.config.toml");
    let out_dir = root.join("pulled");

    let suffix = unique_suffix();
    let schema = format!("cli_parity_{suffix}");
    let table_logs = format!("audit_logs_{suffix}");
    let table_meta = format!("audit_meta_{suffix}");
    let table_skip = format!("temp_logs_{suffix}");

    let mut pg = pg_client();
    pg.batch_execute(&format!(
        r#"
CREATE SCHEMA IF NOT EXISTS "{schema}";
DROP TABLE IF EXISTS "{schema}"."{table_logs}";
DROP TABLE IF EXISTS "{schema}"."{table_meta}";
DROP TABLE IF EXISTS public."{table_skip}";

CREATE TABLE "{schema}"."{table_logs}" (
  id SERIAL PRIMARY KEY,
  user_name TEXT NOT NULL
);

CREATE TABLE "{schema}"."{table_meta}" (
  id SERIAL PRIMARY KEY,
  detail TEXT
);

CREATE TABLE public."{table_skip}" (
  id SERIAL PRIMARY KEY,
  body TEXT
);
"#
    ))
    .expect("seed postgres tables");

    fs::write(
        &cfg_path,
        format!(
            r#"
dialect = "postgresql"
out = '{out}'

[dbCredentials]
url = '{url}'
"#,
            out = out_dir.to_string_lossy(),
            url = pg_url(),
        ),
    )
    .expect("write config");

    cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args([
            "--config",
            &cfg_path.to_string_lossy(),
            "pull",
            "--schemaFilters",
            &schema,
            "--tablesFilter",
            &format!("audit_*_{suffix}"),
            "--casing",
            "preserve",
            "--breakpoints",
            "false",
        ])
        .assert()
        .success();

    let schema_rs = fs::read_to_string(out_dir.join("schema.rs")).expect("read schema.rs");
    // Dynamic table names prevent exact match, but we can check structural elements
    assert!(
        schema_rs.contains(&format!("pub {table_logs}")),
        "schema.rs should contain pub field for {table_logs}"
    );
    assert!(
        schema_rs.contains("pub user_name: String"),
        "schema.rs should contain user_name field with preserve casing"
    );
    assert!(
        !schema_rs.contains(&table_skip),
        "schema.rs should not contain filtered-out table {table_skip}"
    );

    let migration_dir = first_migration_dir(&out_dir);
    let migration_sql = fs::read_to_string(migration_dir.join("migration.sql")).expect("read sql");
    assert!(
        migration_sql.contains(&format!("\"{table_logs}\"")),
        "migration SQL should contain quoted table name {table_logs}"
    );
    assert!(
        migration_sql.contains(&format!("\"{table_meta}\"")),
        "migration SQL should contain quoted table name {table_meta}"
    );
    assert!(
        !migration_sql.contains(&table_skip),
        "migration SQL should not contain filtered-out table {table_skip}"
    );
    assert!(
        !migration_sql.contains("--> statement-breakpoint"),
        "breakpoints should be disabled"
    );

    pg.batch_execute(&format!(
        r#"
DROP TABLE IF EXISTS "{schema}"."{table_logs}";
DROP TABLE IF EXISTS "{schema}"."{table_meta}";
DROP TABLE IF EXISTS public."{table_skip}";
DROP SCHEMA IF EXISTS "{schema}";
"#
    ))
    .expect("cleanup postgres tables");
}

/// Creates `table_sql` (`{schema}` stands for a fresh schema), pulls that
/// schema with `pull_args`, then plans a push of the pulled schema. Returns
/// the pulled `schema.rs` and the `push --explain` output.
fn pull_then_explain_push(table_sql: &str, pull_args: &[&str]) -> (String, String) {
    let _database = lock_database();
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    let cfg_path = root.join("drizzle.config.toml");
    let out_dir = root.join("pulled");
    let schema = format!("cli_pull_push_{}", unique_suffix());

    let mut pg = pg_client();
    pg.batch_execute(&format!(
        "CREATE SCHEMA \"{schema}\"; {}",
        table_sql.replace("{schema}", &schema)
    ))
    .expect("create the pulled schema");

    fs::write(
        &cfg_path,
        format!(
            r#"
dialect = "postgresql"
schema = '{schema_rs}'
out = '{out}'
schemaFilter = ["{schema}"]

[dbCredentials]
url = '{url}'
"#,
            schema_rs = out_dir.join("schema.rs").to_string_lossy(),
            out = out_dir.to_string_lossy(),
            url = pg_url(),
        ),
    )
    .expect("write config");

    cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args(["--config", &cfg_path.to_string_lossy(), "pull"])
        .args(pull_args)
        .assert()
        .success();
    let schema_rs = fs::read_to_string(out_dir.join("schema.rs")).expect("read schema.rs");

    let push = cargo_bin_cmd!("drizzle")
        .current_dir(root)
        .args(["--config", &cfg_path.to_string_lossy(), "push", "--explain"])
        .output()
        .expect("run push --explain");
    pg.batch_execute(&format!("DROP SCHEMA \"{schema}\" CASCADE;"))
        .expect("drop the pulled schema");
    assert!(
        push.status.success(),
        "push --explain failed:\n{}",
        String::from_utf8_lossy(&push.stderr)
    );
    (
        schema_rs,
        String::from_utf8_lossy(&push.stdout).into_owned(),
    )
}

/// drizzle-orm#6495: PostgreSQL stores `random() * 10` with the cast it
/// implies, which the pulled schema leaves out.
#[test]
fn push_after_pull_keeps_expression_defaults() {
    let (schema_rs, push) = pull_then_explain_push(
        r#"CREATE TABLE "{schema}"."t" (
            "id" integer PRIMARY KEY,
            "ratio" double precision DEFAULT (random() * 10),
            "amount" bigint DEFAULT (random() * 10),
            "price" numeric(10, 2) DEFAULT (random() * 10)
        );"#,
        &[],
    );
    assert!(
        schema_rs.contains("default = (random() * (10))"),
        "{schema_rs}"
    );
    assert!(schema_rs.contains("NUMERIC(10, 2)"), "{schema_rs}");
    assert!(
        push.contains("No schema changes detected."),
        "{schema_rs}\n{push}"
    );
}

#[test]
fn push_after_pull_keeps_serial_columns() {
    let (schema_rs, push) = pull_then_explain_push(
        r#"CREATE TABLE "{schema}"."posts" (
            "id" serial PRIMARY KEY,
            "views" bigserial,
            "title" text
        );"#,
        &[],
    );
    assert!(
        schema_rs.contains("#[column(serial, primary)]"),
        "{schema_rs}"
    );
    assert!(
        push.contains("No schema changes detected."),
        "{schema_rs}\n{push}"
    );
}

#[test]
fn push_after_pull_keeps_timestamp_and_time_precision() {
    for date_time in ["chrono", "jiff"] {
        let (schema_rs, push) = pull_then_explain_push(
            r#"CREATE TABLE "{schema}"."events" (
                "id" integer PRIMARY KEY,
                "at" timestamp(3) NOT NULL,
                "instant" timestamptz(0),
                "starts" time(2)
            );"#,
            &["--datetime", date_time],
        );
        for attr in [
            "#[column(TIMESTAMP(3))]",
            "#[column(TIMESTAMPTZ(0))]",
            "#[column(TIME(2))]",
        ] {
            assert!(schema_rs.contains(attr), "missing `{attr}`:\n{schema_rs}");
        }
        assert!(
            push.contains("No schema changes detected."),
            "{schema_rs}\n{push}"
        );
    }
}

#[test]
fn pull_with_jiff_date_time_types_pushes_nothing() {
    let (schema_rs, push) = pull_then_explain_push(
        r#"CREATE TABLE "{schema}"."events" (
            "id" integer PRIMARY KEY,
            "day" date NOT NULL,
            "at" time,
            "local" timestamp NOT NULL,
            "instant" timestamptz DEFAULT now()
        );"#,
        &["--datetime", "jiff"],
    );
    for field in [
        "pub day: jiff::civil::Date,",
        "pub at: Option<jiff::civil::Time>,",
        "pub local: jiff::civil::DateTime,",
        "pub instant: Option<jiff::Timestamp>,",
    ] {
        assert!(schema_rs.contains(field), "missing `{field}`:\n{schema_rs}");
    }
    assert!(
        push.contains("No schema changes detected."),
        "{schema_rs}\n{push}"
    );
}
