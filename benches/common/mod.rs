//! The scenarios every driver runs, each through drizzle and, where a raw
//! counterpart is listed, through the bare driver.
//!
//! Rules that keep the pairs comparable:
//!
//! - Connecting, creating tables and seeding happen before the timed section.
//!   Every scenario runs on one warm connection.
//! - Raw code uses the same connection, runs the same SQL, returns the same
//!   owned rows, and handles statements the way drizzle does on that driver, so
//!   a pair differs only in the query builder.
//! - Reads and writes use different tables. A write scenario starts every
//!   sample from the same table contents.

use drizzle_core::error::DrizzleError;
use std::future::Future;

pub const USERS: i32 = 1_000;
pub const POSTS: i32 = 2_000;
pub const ACCOUNTS: i32 = 100;
pub const BULK: i32 = 1_000;

pub type Row = (i32, String, String);

/// How a driver's futures are driven.
pub trait Runner {
    fn run<F: Future>(&self, future: F) -> F::Output;
}

impl Runner for tokio::runtime::Runtime {
    fn run<F: Future>(&self, future: F) -> F::Output {
        self.block_on(future)
    }
}

/// Blocking drivers: the future has no await points, so one poll finishes it.
#[allow(dead_code, reason = "unused when only async drivers are enabled")]
pub struct Blocking;

impl Runner for Blocking {
    fn run<F: Future>(&self, future: F) -> F::Output {
        futures_util::FutureExt::now_or_never(future).expect("a blocking driver never waits")
    }
}

/// The current-thread runtime of the async drivers.
#[allow(dead_code, reason = "unused when only a blocking driver is enabled")]
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

pub type TxResult = Result<(), DrizzleError>;

pub fn name(i: impl std::fmt::Display) -> String {
    format!("User {i}")
}

pub fn email(i: impl std::fmt::Display) -> String {
    format!("user{i}@x.dev")
}

/// Empty `bench_accounts`, then insert ids `1..=rows`.
pub fn accounts_sql(clear: &str, rows: i32) -> String {
    let mut sql = format!("{clear};");
    for id in 1..=rows {
        let separator = if id == 1 {
            " INSERT INTO bench_accounts (id, name, email) VALUES "
        } else {
            ", "
        };
        sql += &format!("{separator}({id}, '{}', '{}')", name(id), email(id));
    }
    sql
}

/// Run every scenario on one driver.
///
/// `[$aw]` is `[]` for a blocking driver and `[.await]` for an async one;
/// `[$asy]` is `[]` or `[async]`. The caller's `User`, `Post` and `Account`
/// tables and their insert and update models must be in scope. `prepared` is
/// what a prepared statement runs on, given the drizzle handle.
macro_rules! bench_driver {
    (
        $c:expr, $driver:literal, $runner:expr,
        await: [$($aw:tt)*], async: [$($asy:tt)*],
        raw: $raw:expr, drizzle: $db:expr, conn: $conn:ident,
        prepared: |$handle:ident| $executor:expr,
        clear: $clear:literal, begin: $begin:literal, tx: $tx:expr $(,)?
    ) => {{
        use common::Runner as _;
        let c: &mut criterion::Criterion = $c;
        let runner = $runner;
        #[allow(unused_mut, reason = "only some drivers need a mutable connection")]
        let mut raw = $raw;
        #[allow(unused_mut, reason = "only some drivers need a mutable handle")]
        let (mut db, Schema { user, post, account }) = $db;

        runner.run(async {
            db.insert(user)
                .values((1..=common::USERS).map(|i| {
                    InsertUser::new(common::name(i), common::email(i)).with_id(i)
                }))
                .execute() $($aw)*
                .expect("seed users");
            for chunk in 0..common::POSTS / 500 {
                db.insert(post)
                    .values((1..=500).map(|i| {
                        let id = chunk * 500 + i;
                        InsertPost::new(format!("Post {id}"), "body", (id - 1) / 10 + 1).with_id(id)
                    }))
                    .execute() $($aw)*
                    .expect("seed posts");
            }
        });
        // Both sides use one connection, and resets go through the raw driver so
        // they do not disturb drizzle's statement cache.
        macro_rules! reset_accounts {
            ($rows:expr) => {
                raw.batch(db.$conn(), &common::accounts_sql($clear, $rows)) $($aw)*
            };
        }

        // Benchmarks the raw and the drizzle version of a query, once both have
        // returned the same result.
        macro_rules! pair {
            ($group:ident, $raw_id:expr, $drizzle_id:expr, $raw_side:expr, $drizzle_side:expr) => {
                assert_eq!(
                    runner.run(async { $raw_side }),
                    runner.run(async { $drizzle_side }),
                    "raw and drizzle disagree"
                );
                $group.bench_function($raw_id, |b| b.iter(|| runner.run(async { $raw_side })));
                $group.bench_function($drizzle_id, |b| {
                    b.iter(|| runner.run(async { $drizzle_side }))
                });
            };
        }

        let mut group = c.benchmark_group(concat!($driver, "/select_by_id"));
        pair!(group, "raw", "drizzle", raw.by_id(db.$conn(), 500) $($aw)*, {
            let rows: Vec<common::Row> = db
                .select((user.id, user.name, user.email))
                .from(user)
                .r#where(eq(user.id, 500))
                .all() $($aw)*
                .expect("select by id");
            rows
        });
        group.finish();

        // The explicit `.prepare()` API. Only rusqlite's raw side differs from
        // the group above, because the other drivers reuse statements anyway.
        let id = user.id.placeholder("id");
        let find = db
            .select((user.id, user.name, user.email))
            .from(user)
            .r#where(eq(user.id, id))
            .prepare()
            .into_owned();
        let mut group = c.benchmark_group(concat!($driver, "/select_by_id_prepared"));
        pair!(group, "raw", "drizzle", raw.by_id_prepared(db.$conn(), 500) $($aw)*, {
            let $handle = &mut db;
            let rows: Vec<common::Row> =
                find.all($executor, [id.bind(500)]) $($aw)* .expect("prepared select");
            rows
        });
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/select_rows"));
        for n in [10_usize, 100, 1_000] {
            group.throughput(criterion::Throughput::Elements(n as u64));
            pair!(
                group,
                criterion::BenchmarkId::new("raw", n),
                criterion::BenchmarkId::new("drizzle", n),
                raw.rows(db.$conn(), n as i64) $($aw)*,
                {
                    let rows: Vec<common::Row> = db
                        .select((user.id, user.name, user.email))
                        .from(user)
                        .order_by([asc(user.id)])
                        .limit(n)
                        .all() $($aw)*
                        .expect("select rows");
                    rows
                }
            );
        }
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/join"));
        pair!(group, "raw", "drizzle", raw.join(db.$conn(), 10) $($aw)*, {
            let rows: Vec<(String, String)> = db
                .select((user.name, post.title))
                .from(user)
                .inner_join((post, eq(user.id, post.author_id)))
                .r#where(lte(user.id, 10))
                .all() $($aw)*
                .expect("join");
            rows
        });
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/read"));
        group.bench_function("count", |b| {
            b.iter(|| runner.run(async {
                let rows: Vec<(i64,)> = db
                    .select((count(user.id),))
                    .from(user)
                    .all() $($aw)*
                    .expect("count");
                rows
            }))
        });
        group.bench_function("page_by_name", |b| {
            b.iter(|| runner.run(async {
                let rows: Vec<common::Row> = db
                    .select((user.id, user.name, user.email))
                    .from(user)
                    .order_by([asc(user.name)])
                    .limit(10)
                    .offset(20)
                    .all() $($aw)*
                    .expect("page");
                rows
            }))
        });
        #[cfg(feature = "query")]
        group.bench_function("users_with_posts", |b| {
            b.iter(|| runner.run(async {
                db.query(user)
                    .with(user.author_posts())
                    .order_by([asc(user.id)])
                    .limit(25)
                    .find_many() $($aw)*
                    .expect("relations")
            }))
        });
        group.finish();

        // The table grows by one row per iteration within a sample, equally for
        // both sides, and shrinks back before the next sample.
        let mut group = c.benchmark_group(concat!($driver, "/insert"));
        group.bench_function("raw", |b| {
            b.iter_custom(|iters| runner.run(async {
                reset_accounts!(0);
                let start = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(raw.insert(db.$conn(), "one", "one@x.dev") $($aw)*);
                }
                start.elapsed()
            }))
        });
        group.bench_function("drizzle", |b| {
            b.iter_custom(|iters| runner.run(async {
                reset_accounts!(0);
                let start = std::time::Instant::now();
                for _ in 0..iters {
                    let inserted = db
                        .insert(account)
                        .values([InsertAccount::new("one", "one@x.dev")])
                        .execute() $($aw)*
                        .expect("insert");
                    std::hint::black_box(inserted);
                }
                start.elapsed()
            }))
        });
        group.bench_function("drizzle_returning", |b| {
            b.iter_custom(|iters| runner.run(async {
                reset_accounts!(0);
                let start = std::time::Instant::now();
                for _ in 0..iters {
                    let rows: Vec<common::Row> = db
                        .insert(account)
                        .values([InsertAccount::new("one", "one@x.dev")])
                        .returning((account.id, account.name, account.email))
                        .all() $($aw)*
                        .expect("insert returning");
                    std::hint::black_box(rows);
                }
                start.elapsed()
            }))
        });
        group.finish();

        // One statement, `BULK` rows, into an empty table.
        let mut group = c.benchmark_group(concat!($driver, "/insert_bulk"));
        group.throughput(criterion::Throughput::Elements(common::BULK as u64));
        group.bench_function("raw", |b| {
            b.iter_custom(|iters| runner.run(async {
                let mut elapsed = std::time::Duration::ZERO;
                for _ in 0..iters {
                    reset_accounts!(0);
                    let rows: Vec<(String, String)> =
                        (0..common::BULK).map(|i| (common::name(i), common::email(i))).collect();
                    let start = std::time::Instant::now();
                    std::hint::black_box(raw.insert_bulk(db.$conn(), rows) $($aw)*);
                    elapsed += start.elapsed();
                }
                elapsed
            }))
        });
        group.bench_function("drizzle", |b| {
            b.iter_custom(|iters| runner.run(async {
                let mut elapsed = std::time::Duration::ZERO;
                for _ in 0..iters {
                    reset_accounts!(0);
                    let rows: Vec<_> = (0..common::BULK)
                        .map(|i| InsertAccount::new(common::name(i), common::email(i)))
                        .collect();
                    let start = std::time::Instant::now();
                    let inserted =
                        db.insert(account).values(rows).execute() $($aw)* .expect("bulk insert");
                    std::hint::black_box(inserted);
                    elapsed += start.elapsed();
                }
                elapsed
            }))
        });
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/update_by_id"));
        runner.run(async { reset_accounts!(common::ACCOUNTS) });
        pair!(group, "raw", "drizzle", raw.update(db.$conn(), 50, "renamed") $($aw)* as u64, {
            db.update(account)
                .set(UpdateAccount::default().with_name("renamed"))
                .r#where(eq(account.id, 50))
                .execute() $($aw)*
                .expect("update") as u64
        });
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/write"));
        runner.run(async { reset_accounts!(common::ACCOUNTS) });
        group.bench_function("upsert_existing", |b| {
            b.iter(|| runner.run(async {
                db.insert(account)
                    .values([InsertAccount::new("up", "up@x.dev").with_id(50)])
                    .on_conflict(account.id)
                    .do_update(UpdateAccount::default().with_name("up").with_email("up@x.dev"))
                    .execute() $($aw)*
                    .expect("upsert")
            }))
        });
        group.bench_function("delete_by_id", |b| {
            b.iter_custom(|iters| runner.run(async {
                let mut elapsed = std::time::Duration::ZERO;
                let mut left = iters;
                while left > 0 {
                    reset_accounts!(common::ACCOUNTS);
                    let ids = left.min(common::ACCOUNTS as u64) as i32;
                    let start = std::time::Instant::now();
                    for id in 1..=ids {
                        let deleted = db
                            .delete(account)
                            .r#where(eq(account.id, id))
                            .execute() $($aw)*
                            .expect("delete");
                        std::hint::black_box(deleted);
                    }
                    elapsed += start.elapsed();
                    left -= ids as u64;
                }
                elapsed
            }))
        });
        group.finish();

        let mut group = c.benchmark_group(concat!($driver, "/transaction_10_updates"));
        runner.run(async { reset_accounts!(common::ACCOUNTS) });
        group.bench_function("raw", |b| {
            b.iter(|| runner.run(async {
                raw.batch(db.$conn(), $begin) $($aw)*;
                for id in 1..=10 {
                    raw.update(db.$conn(), id, "renamed") $($aw)*;
                }
                raw.batch(db.$conn(), "COMMIT") $($aw)*;
            }))
        });
        group.bench_function("drizzle", |b| {
            b.iter(|| runner.run(async {
                db.transaction($tx, $($asy)* |tx| {
                    for id in 1..=10 {
                        tx.update(account)
                            .set(UpdateAccount::default().with_name("renamed"))
                            .r#where(eq(account.id, id))
                            .execute() $($aw)* ?;
                    }
                    common::TxResult::Ok(())
                }) $($aw)*
                .expect("transaction")
            }))
        });
        group.finish();
    }};
}
