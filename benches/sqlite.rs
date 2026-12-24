//! SQLite drivers: drizzle against the bare driver, in memory unless noted.

#[macro_use]
mod common;

use criterion::{Criterion, criterion_group, criterion_main};
use drizzle::core::SQLColumn;
use drizzle::core::expr::{count, eq, gt, lte};
use drizzle::sqlite::builder::QueryBuilder;
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::prelude::*;
use std::hint::black_box;

#[SQLiteTable(name = "bench_users")]
struct User {
    #[column(primary)]
    id: i32,
    name: String,
    email: String,
}

#[SQLiteTable(name = "bench_posts")]
struct Post {
    #[column(primary)]
    id: i32,
    title: String,
    body: String,
    #[column(references = User::id)]
    author_id: i32,
}

/// The table the write scenarios change.
#[SQLiteTable(name = "bench_accounts")]
struct Account {
    #[column(primary)]
    id: i32,
    name: String,
    email: String,
}

#[derive(SQLiteSchema)]
struct Schema {
    user: User,
    post: Post,
    account: Account,
}

const BY_ID: &str = "SELECT id, name, email FROM bench_users WHERE id = ?1";
const ROWS: &str = "SELECT id, name, email FROM bench_users ORDER BY id LIMIT ?1";
const JOIN: &str = "SELECT u.name, p.title FROM bench_users u \
     INNER JOIN bench_posts p ON u.id = p.author_id WHERE u.id <= ?1";
const INSERT: &str = "INSERT INTO bench_accounts (name, email) VALUES (?1, ?2)";
const UPDATE: &str = "UPDATE bench_accounts SET name = ?1 WHERE id = ?2";

fn bulk_sql(rows: usize) -> String {
    let mut sql = String::from("INSERT INTO bench_accounts (name, email) VALUES ");
    for row in 0..rows {
        sql.push_str(if row == 0 { "(?, ?)" } else { ", (?, ?)" });
    }
    sql
}

/// drizzle prepares a builder query afresh on rusqlite, so the raw side does
/// too, except in `by_id_prepared`.
#[cfg(feature = "rusqlite")]
mod rusqlite_raw {
    use super::common::Row;
    use rusqlite::{Connection, params, params_from_iter};

    pub struct Raw;

    impl Raw {
        pub fn batch(&self, conn: &Connection, sql: &str) {
            conn.execute_batch(sql).expect("batch");
        }

        pub fn by_id(&self, conn: &Connection, id: i32) -> Vec<Row> {
            self.select(conn, super::BY_ID, i64::from(id))
        }

        pub fn rows(&self, conn: &Connection, limit: i64) -> Vec<Row> {
            self.select(conn, super::ROWS, limit)
        }

        fn select(&self, conn: &Connection, sql: &str, param: i64) -> Vec<Row> {
            Self::read(&mut conn.prepare(sql).expect("prepare"), param)
        }

        /// drizzle's `.prepare()` goes through rusqlite's statement cache.
        pub fn by_id_prepared(&self, conn: &Connection, id: i32) -> Vec<Row> {
            let mut stmt = conn.prepare_cached(super::BY_ID).expect("prepare");
            Self::read(&mut stmt, i64::from(id))
        }

        fn read(stmt: &mut rusqlite::Statement<'_>, param: i64) -> Vec<Row> {
            stmt.query_map([param], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        }

        pub fn join(&self, conn: &Connection, max_id: i32) -> Vec<(String, String)> {
            conn.prepare(super::JOIN)
                .expect("prepare")
                .query_map([max_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        }

        pub fn insert(&self, conn: &Connection, name: &str, email: &str) -> usize {
            conn.prepare(super::INSERT)
                .expect("prepare")
                .execute([name, email])
                .expect("insert")
        }

        pub fn insert_bulk(&self, conn: &Connection, rows: Vec<(String, String)>) -> usize {
            let sql = super::bulk_sql(rows.len());
            let values = rows.into_iter().flat_map(|(name, email)| [name, email]);
            conn.prepare(&sql)
                .expect("prepare")
                .execute(params_from_iter(values))
                .expect("bulk insert")
        }

        pub fn update(&self, conn: &Connection, id: i32, name: &str) -> usize {
            conn.prepare(super::UPDATE)
                .expect("prepare")
                .execute(params![name, id])
                .expect("update")
        }
    }
}

/// drizzle goes through turso's statement cache, so the raw side does too.
#[cfg(feature = "turso")]
mod turso_raw {
    use super::common::Row;
    use turso::{Connection, IntoParams, Rows, params_from_iter};

    pub struct Raw;

    impl Raw {
        pub async fn batch(&self, conn: &Connection, sql: &str) {
            conn.execute_batch(sql).await.expect("batch");
        }

        async fn query(&self, conn: &Connection, sql: &str, params: impl IntoParams) -> Rows {
            let mut stmt = conn.prepare_cached(sql).await.expect("prepare");
            stmt.query(params).await.expect("query")
        }

        async fn execute(&self, conn: &Connection, sql: &str, params: impl IntoParams) -> u64 {
            let mut stmt = conn.prepare_cached(sql).await.expect("prepare");
            stmt.execute(params).await.expect("execute")
        }

        pub async fn by_id(&self, conn: &Connection, id: i32) -> Vec<Row> {
            self.select(conn, super::BY_ID, i64::from(id)).await
        }

        pub async fn by_id_prepared(&self, conn: &Connection, id: i32) -> Vec<Row> {
            self.by_id(conn, id).await
        }

        pub async fn rows(&self, conn: &Connection, limit: i64) -> Vec<Row> {
            self.select(conn, super::ROWS, limit).await
        }

        async fn select(&self, conn: &Connection, sql: &str, param: i64) -> Vec<Row> {
            let mut rows = self.query(conn, sql, [param]).await;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.expect("row") {
                out.push((
                    row.get(0).expect("id"),
                    row.get(1).expect("name"),
                    row.get(2).expect("email"),
                ));
            }
            out
        }

        pub async fn join(&self, conn: &Connection, max_id: i32) -> Vec<(String, String)> {
            let mut rows = self.query(conn, super::JOIN, [max_id]).await;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.expect("row") {
                out.push((row.get(0).expect("name"), row.get(1).expect("title")));
            }
            out
        }

        pub async fn insert(&self, conn: &Connection, name: &str, email: &str) -> u64 {
            self.execute(conn, super::INSERT, [name, email]).await
        }

        pub async fn insert_bulk(&self, conn: &Connection, rows: Vec<(String, String)>) -> u64 {
            let sql = super::bulk_sql(rows.len());
            let values = rows.into_iter().flat_map(|(name, email)| [name, email]);
            self.execute(conn, &sql, params_from_iter(values)).await
        }

        pub async fn update(&self, conn: &Connection, id: i32, name: &str) -> u64 {
            self.execute(conn, super::UPDATE, (name, id)).await
        }
    }
}

/// libsql has no statement cache. drizzle keeps its last statement compiled, so
/// the raw side keeps its statements too.
#[cfg(feature = "libsql")]
mod libsql_raw {
    use super::common::Row;
    use libsql::params::IntoParams;
    use libsql::{Connection, Statement, params_from_iter};
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct Raw {
        statements: HashMap<String, Statement>,
    }

    impl Raw {
        pub async fn batch(&self, conn: &Connection, sql: &str) {
            conn.execute_batch(sql).await.expect("batch");
        }

        async fn statement(&mut self, conn: &Connection, sql: &str) -> &Statement {
            if !self.statements.contains_key(sql) {
                let stmt = conn.prepare(sql).await.expect("prepare");
                self.statements.insert(sql.to_owned(), stmt);
            }
            let stmt = &self.statements[sql];
            stmt.reset();
            stmt
        }

        async fn execute(
            &mut self,
            conn: &Connection,
            sql: &str,
            params: impl IntoParams,
        ) -> usize {
            let stmt = self.statement(conn, sql).await;
            stmt.execute(params).await.expect("execute")
        }

        pub async fn by_id(&mut self, conn: &Connection, id: i32) -> Vec<Row> {
            self.select(conn, super::BY_ID, i64::from(id)).await
        }

        pub async fn by_id_prepared(&mut self, conn: &Connection, id: i32) -> Vec<Row> {
            self.by_id(conn, id).await
        }

        pub async fn rows(&mut self, conn: &Connection, limit: i64) -> Vec<Row> {
            self.select(conn, super::ROWS, limit).await
        }

        async fn select(&mut self, conn: &Connection, sql: &str, param: i64) -> Vec<Row> {
            let stmt = self.statement(conn, sql).await;
            let mut rows = stmt.query([param]).await.expect("query");
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.expect("row") {
                out.push((
                    row.get(0).expect("id"),
                    row.get(1).expect("name"),
                    row.get(2).expect("email"),
                ));
            }
            out
        }

        pub async fn join(&mut self, conn: &Connection, max_id: i32) -> Vec<(String, String)> {
            let stmt = self.statement(conn, super::JOIN).await;
            let mut rows = stmt.query([max_id]).await.expect("query");
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.expect("row") {
                out.push((row.get(0).expect("name"), row.get(1).expect("title")));
            }
            out
        }

        pub async fn insert(&mut self, conn: &Connection, name: &str, email: &str) -> usize {
            self.execute(conn, super::INSERT, [name, email]).await
        }

        pub async fn insert_bulk(
            &mut self,
            conn: &Connection,
            rows: Vec<(String, String)>,
        ) -> usize {
            let sql = super::bulk_sql(rows.len());
            let values = rows.into_iter().flat_map(|(name, email)| [name, email]);
            self.execute(conn, &sql, params_from_iter(values)).await
        }

        pub async fn update(&mut self, conn: &Connection, id: i32, name: &str) -> usize {
            self.execute(conn, super::UPDATE, (name, id)).await
        }
    }
}

#[cfg(feature = "rusqlite")]
fn open_rusqlite(path: &str) -> (drizzle::sqlite::rusqlite::Drizzle<Schema>, Schema) {
    let conn = rusqlite::Connection::open(path).expect("open");
    let (db, schema) = drizzle::sqlite::rusqlite::Drizzle::<Schema>::new(conn);
    db.create().expect("create");
    (db, schema)
}

#[cfg(feature = "turso")]
async fn open_turso(
    path: &str,
) -> (
    turso::Database,
    drizzle::sqlite::turso::Drizzle<Schema>,
    Schema,
) {
    let database = turso::Builder::new_local(path).build().await.expect("open");
    let conn = database.connect().expect("connect");
    let (db, schema) = drizzle::sqlite::turso::Drizzle::<Schema>::new(conn);
    db.create().await.expect("create");
    (database, db, schema)
}

#[cfg(feature = "libsql")]
async fn open_libsql(
    path: &str,
) -> (
    libsql::Database,
    drizzle::sqlite::libsql::Drizzle<Schema>,
    Schema,
) {
    let database = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("open");
    let conn = database.connect().expect("connect");
    let (db, schema) = drizzle::sqlite::libsql::Drizzle::<Schema>::new(conn);
    db.create().await.expect("create");
    (database, db, schema)
}

#[cfg(feature = "rusqlite")]
fn bench_rusqlite(c: &mut Criterion) {
    bench_driver!(
        c, "rusqlite", common::Blocking, await: [], async: [],
        raw: rusqlite_raw::Raw,
        drizzle: open_rusqlite(":memory:"),
        conn: conn,
        clear: "DELETE FROM bench_accounts",
        begin: "BEGIN IMMEDIATE",
        tx: SQLiteTransactionType::Immediate,
    );
}

#[cfg(feature = "turso")]
fn bench_turso(c: &mut Criterion) {
    let runtime = common::runtime();
    let (_database, db, schema) = runtime.block_on(open_turso(":memory:"));
    bench_driver!(
        c, "turso", runtime, await: [.await], async: [async],
        raw: turso_raw::Raw,
        drizzle: (db, schema),
        conn: conn,
        clear: "DELETE FROM bench_accounts",
        begin: "BEGIN IMMEDIATE",
        tx: SQLiteTransactionType::Immediate,
    );
}

#[cfg(feature = "libsql")]
fn bench_libsql(c: &mut Criterion) {
    let runtime = common::runtime();
    let (_database, db, schema) = runtime.block_on(open_libsql(":memory:"));
    bench_driver!(
        c, "libsql", runtime, await: [.await], async: [async],
        raw: libsql_raw::Raw::default(),
        drizzle: (db, schema),
        conn: conn,
        clear: "DELETE FROM bench_accounts",
        begin: "BEGIN IMMEDIATE",
        tx: SQLiteTransactionType::Immediate,
    );
}

/// Building SQL text and parameters, without a database.
fn bench_sql(c: &mut Criterion) {
    let Schema { user, account, .. } = Schema::new();
    let mut group = c.benchmark_group("sqlite/build_sql");
    group.bench_function("select_by_id", |b| {
        b.iter(|| {
            let query = QueryBuilder::new::<Schema>()
                .select((user.id, user.name, user.email))
                .from(user)
                .r#where(eq(user.id, black_box(42)))
                .to_sql();
            let (sql, params) = query.build();
            black_box((sql.len(), params.len()))
        });
    });
    group.bench_function("page_by_name", |b| {
        b.iter(|| {
            let query = QueryBuilder::new::<Schema>()
                .select((user.id, user.name, user.email))
                .from(user)
                .r#where(gt(user.id, black_box(10)))
                .order_by([asc(user.name)])
                .limit(10)
                .to_sql();
            let (sql, params) = query.build();
            black_box((sql.len(), params.len()))
        });
    });
    group.bench_function("insert_100_rows", |b| {
        b.iter_batched(
            || {
                (0..100)
                    .map(|i| InsertAccount::new(common::name(i), common::email(i)))
                    .collect::<Vec<_>>()
            },
            |rows| {
                let query = QueryBuilder::new::<Schema>()
                    .insert(account)
                    .values(rows)
                    .to_sql();
                let (sql, params) = query.build();
                black_box((sql.len(), params.len()))
            },
            criterion::BatchSize::SmallInput,
        );
    });
    group.finish();
}

/// Reading a row while another connection holds an open transaction that
/// changed it, on a file in the journal mode each engine uses for concurrent
/// access. Every read must see the old value.
fn bench_read_during_write(c: &mut Criterion) {
    #[allow(unused_macros, reason = "unused when no driver is enabled")]
    macro_rules! read_during_write {
        ($group:ident, $driver:literal, $runner:expr, [$($aw:tt)*], $writer:expr, $db:expr) => {{
            use common::Runner as _;
            let runner = $runner;
            let writer = $writer;
            let (db, Schema { account, .. }) = $db;
            runner.run(async {
                writer.execute_batch(&common::accounts_sql("DELETE FROM bench_accounts", 1))
                    $($aw)* .expect("seed");
                writer
                    .execute_batch("BEGIN IMMEDIATE; UPDATE bench_accounts SET name = 'uncommitted'")
                    $($aw)* .expect("open transaction");
            });
            let read = || runner.run(async {
                let rows: Vec<common::Row> = db
                    .select((account.id, account.name, account.email))
                    .from(account)
                    .r#where(eq(account.id, 1))
                    .all() $($aw)*
                    .expect("read");
                rows
            });
            assert_eq!(read(), [(1, common::name(1), common::email(1))]);
            $group.bench_function($driver, |b| b.iter(read));
            runner.run(async {
                writer.execute_batch("ROLLBACK") $($aw)* .expect("rollback");
            });
        }};
    }

    let dir = tempfile::tempdir().expect("temp dir");
    #[allow(unused_variables, reason = "unused when no driver is enabled")]
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    #[allow(unused_mut, reason = "unused when no driver is enabled")]
    let mut group = c.benchmark_group("sqlite/read_during_write");

    #[cfg(feature = "rusqlite")]
    {
        let path = path("rusqlite.db");
        let writer = rusqlite::Connection::open(&path).expect("open");
        writer
            .pragma_update(None, "journal_mode", "wal")
            .expect("journal mode");
        let db = open_rusqlite(&path);
        read_during_write!(group, "rusqlite_wal", common::Blocking, [], writer, db);
    }

    #[cfg(feature = "turso")]
    {
        let runtime = common::runtime();
        let path = path("turso.db");
        let (writer, database, db, schema) = runtime.block_on(async {
            let (database, db, schema) = open_turso(&path).await;
            db.conn()
                .pragma_update("journal_mode", "'mvcc'")
                .await
                .expect("journal mode");
            let writer = database.connect().expect("connect");
            (writer, database, db, schema)
        });
        read_during_write!(group, "turso_mvcc", runtime, [.await], writer, (db, schema));
        drop(database);
    }

    #[cfg(feature = "libsql")]
    {
        let runtime = common::runtime();
        let path = path("libsql.db");
        let (writer, database, db, schema) = runtime.block_on(async {
            let (database, db, schema) = open_libsql(&path).await;
            db.conn()
                .query("PRAGMA journal_mode = wal", ())
                .await
                .expect("journal mode");
            let writer = database.connect().expect("connect");
            (writer, database, db, schema)
        });
        read_during_write!(group, "libsql_wal", runtime, [.await], writer, (db, schema));
        drop(database);
    }

    group.finish();
}

fn bench_drivers(c: &mut Criterion) {
    #[cfg(feature = "rusqlite")]
    bench_rusqlite(c);
    #[cfg(feature = "turso")]
    bench_turso(c);
    #[cfg(feature = "libsql")]
    bench_libsql(c);
    let _ = c;
}

criterion_group!(sqlite, bench_sql, bench_drivers, bench_read_during_write);
criterion_main!(sqlite);
