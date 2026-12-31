//! PostgreSQL drivers: drizzle against the bare driver, over one connection.
//!
//! `DATABASE_URL` names the server. The tables live in their own
//! `drizzle_bench` schema, which each run recreates and drops at the end. The
//! session turns `synchronous_commit` off, so writes measure the client and the
//! statement rather than the disk's flush.

#[macro_use]
mod common;

use criterion::{Criterion, criterion_group, criterion_main};
use drizzle::core::SQLColumn;
use drizzle::core::expr::{count, eq, lte};
use drizzle::postgres::common::PostgresTransactionType;
use drizzle::postgres::prelude::*;

#[PostgresTable(name = "bench_users")]
struct User {
    #[column(serial, primary)]
    id: i32,
    name: String,
    email: String,
}

#[PostgresTable(name = "bench_posts")]
struct Post {
    #[column(serial, primary)]
    id: i32,
    title: String,
    body: String,
    #[column(references = User::id)]
    author_id: i32,
}

/// The table the write scenarios change.
#[PostgresTable(name = "bench_accounts")]
struct Account {
    #[column(serial, primary)]
    id: i32,
    name: String,
    email: String,
}

#[derive(PostgresSchema)]
struct Schema {
    user: User,
    post: Post,
    account: Account,
}

const BY_ID: &str = "SELECT id, name, email FROM bench_users WHERE id = $1";
const ROWS: &str = "SELECT id, name, email FROM bench_users ORDER BY id LIMIT $1";
const JOIN: &str = "SELECT u.name, p.title FROM bench_users u \
     INNER JOIN bench_posts p ON u.id = p.author_id WHERE u.id <= $1";
const INSERT: &str = "INSERT INTO bench_accounts (name, email) VALUES ($1, $2)";
const UPDATE: &str = "UPDATE bench_accounts SET name = $1 WHERE id = $2";

const SESSION_SQL: &str = "DROP SCHEMA IF EXISTS drizzle_bench CASCADE;
    CREATE SCHEMA drizzle_bench;
    SET search_path TO drizzle_bench;
    SET synchronous_commit TO off;";
const DROP_SQL: &str = "DROP SCHEMA drizzle_bench CASCADE";

fn url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "host=localhost user=postgres password=postgres dbname=drizzle_test".to_string()
    })
}

fn bulk_sql(rows: usize) -> String {
    use std::fmt::Write as _;
    let mut sql = String::from("INSERT INTO bench_accounts (name, email) VALUES ");
    for row in 0..rows {
        let separator = if row == 0 { "" } else { ", " };
        let _ = write!(sql, "{separator}(${}, ${})", row * 2 + 1, row * 2 + 2);
    }
    sql
}

/// drizzle keeps every statement prepared, so the raw side does too.
macro_rules! raw_driver {
    (
        $(#[$meta:meta])* $module:ident, $driver:ident, $client:ty,
        [$($fn:tt)*], [$($aw:tt)*]
    ) => {
        $(#[$meta])*
        mod $module {
            use super::common::Row;
            use std::collections::HashMap;
            use $driver::Statement;
            use $driver::types::ToSql;

            #[derive(Default)]
            pub struct Raw {
                statements: HashMap<String, Statement>,
            }

            impl Raw {
                pub $($fn)* batch(&self, client: $client, sql: &str) {
                    client.batch_execute(sql) $($aw)* .expect("batch");
                }

                $($fn)* statement(&mut self, client: $client, sql: &str) -> Statement {
                    if let Some(statement) = self.statements.get(sql) {
                        return statement.clone();
                    }
                    let statement = client.prepare(sql) $($aw)* .expect("prepare");
                    self.statements.insert(sql.to_owned(), statement.clone());
                    statement
                }

                pub $($fn)* by_id(&mut self, client: $client, id: i32) -> Vec<Row> {
                    self.select(client, super::BY_ID, &id) $($aw)*
                }

                pub $($fn)* by_id_prepared(&mut self, client: $client, id: i32) -> Vec<Row> {
                    self.by_id(client, id) $($aw)*
                }

                pub $($fn)* rows(&mut self, client: $client, limit: i64) -> Vec<Row> {
                    self.select(client, super::ROWS, &limit) $($aw)*
                }

                $($fn)* select(
                    &mut self,
                    client: $client,
                    sql: &str,
                    param: &(dyn ToSql + Sync),
                ) -> Vec<Row> {
                    let statement = self.statement(client, sql) $($aw)*;
                    let rows = client.query(&statement, &[param]) $($aw)* .expect("query");
                    rows.iter().map(|row| (row.get(0), row.get(1), row.get(2))).collect()
                }

                pub $($fn)* join(&mut self, client: $client, max_id: i32) -> Vec<(String, String)> {
                    let statement = self.statement(client, super::JOIN) $($aw)*;
                    let rows = client.query(&statement, &[&max_id]) $($aw)* .expect("query");
                    rows.iter().map(|row| (row.get(0), row.get(1))).collect()
                }

                pub $($fn)* insert(&mut self, client: $client, name: &str, email: &str) -> u64 {
                    let statement = self.statement(client, super::INSERT) $($aw)*;
                    client.execute(&statement, &[&name, &email]) $($aw)* .expect("insert")
                }

                pub $($fn)* insert_bulk(
                    &mut self,
                    client: $client,
                    rows: Vec<(String, String)>,
                ) -> u64 {
                    let statement = self.statement(client, &super::bulk_sql(rows.len())) $($aw)*;
                    let params: Vec<&(dyn ToSql + Sync)> = rows
                        .iter()
                        .flat_map(|(name, email)| [name as &(dyn ToSql + Sync), email])
                        .collect();
                    client.execute(&statement, &params) $($aw)* .expect("bulk insert")
                }

                pub $($fn)* update(&mut self, client: $client, id: i32, name: &str) -> u64 {
                    let statement = self.statement(client, super::UPDATE) $($aw)*;
                    client.execute(&statement, &[&name, &id]) $($aw)* .expect("update")
                }
            }
        }
    };
}

raw_driver!(
    #[cfg(feature = "postgres-sync")]
    sync_raw, postgres, &mut postgres::Client, [fn], []
);
raw_driver!(
    #[cfg(feature = "tokio-postgres")]
    tokio_raw, tokio_postgres, &tokio_postgres::Client, [async fn], [.await]
);

#[cfg(feature = "postgres-sync")]
fn bench_sync(c: &mut Criterion) {
    let connect = || {
        let mut client = postgres::Client::connect(&url(), postgres::NoTls).expect("connect");
        client.batch_execute(SESSION_SQL).expect("session");
        let (db, schema) = drizzle::postgres::sync::Drizzle::<Schema>::new(client);
        db.create().expect("create");
        (db, schema)
    };
    bench_driver!(
        c, "postgres-sync", common::Blocking, await: [], async: [],
        raw: sync_raw::Raw::default(),
        drizzle: connect(),
        conn: conn_mut,
        prepared: |db| db.conn_mut(),
        clear: "TRUNCATE bench_accounts",
        begin: "BEGIN",
        tx: PostgresTransactionType::default(),
    );
    postgres::Client::connect(&url(), postgres::NoTls)
        .expect("connect")
        .batch_execute(DROP_SQL)
        .expect("drop schema");
}

#[cfg(feature = "tokio-postgres")]
fn bench_tokio(c: &mut Criterion) {
    async fn connect() -> tokio_postgres::Client {
        let (client, connection) = tokio_postgres::connect(&url(), tokio_postgres::NoTls)
            .await
            .expect("connect");
        tokio::spawn(connection);
        client
    }

    let runtime = common::runtime();
    let db = runtime.block_on(async {
        let client = connect().await;
        client.batch_execute(SESSION_SQL).await.expect("session");
        let (db, schema) = drizzle::postgres::tokio::Drizzle::<Schema>::new(client);
        db.create().await.expect("create");
        (db, schema)
    });
    bench_driver!(
        c, "tokio-postgres", &runtime, await: [.await], async: [async],
        raw: tokio_raw::Raw::default(),
        drizzle: db,
        conn: conn,
        prepared: |db| db.conn(),
        clear: "TRUNCATE bench_accounts",
        begin: "BEGIN",
        tx: PostgresTransactionType::default(),
    );
    runtime.block_on(async {
        let client = connect().await;
        client.batch_execute(DROP_SQL).await.expect("drop schema");
    });
}

fn bench_drivers(c: &mut Criterion) {
    #[cfg(feature = "postgres-sync")]
    bench_sync(c);
    #[cfg(feature = "tokio-postgres")]
    bench_tokio(c);
    let _ = c;
}

criterion_group!(postgres_benches, bench_drivers);
criterion_main!(postgres_benches);
