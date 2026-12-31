use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use drizzle_migrations::{Migration, Tracking};

use super::TestDb;

/// A schema of the test's own, which is dropped with this.
pub struct TestSchema {
    pub name: String,
    drop: fn(String),
    claimed: Option<Claim>,
}

/// Schemas with fixed names, and the lock on all of them.
struct Claim {
    names: Vec<&'static str>,
    _lock: MutexGuard<'static, ()>,
}

/// The tables in a schema with a fixed name are for one test at a time: the
/// tests of one function run once per driver, side by side.
///
/// Not an advisory lock: a session that waits for one keeps
/// `CREATE INDEX CONCURRENTLY` in the session that has it waiting too.
static FIXED_SCHEMAS: Mutex<()> = Mutex::new(());

impl TestSchema {
    /// Drops the schema `name`, which the tables of this test name, now and
    /// after the test. Other tests that claim one wait until then.
    pub fn claim(&mut self, name: &'static str) {
        let claim = self.claimed.get_or_insert_with(|| Claim {
            names: Vec::new(),
            _lock: FIXED_SCHEMAS.lock().unwrap_or_else(PoisonError::into_inner),
        });
        claim.names.push(name);
        (self.drop)(drop_sql(name));
    }

    /// The statements that make the schema and set it as the search path.
    fn create_sql(&self) -> String {
        let name = &self.name;
        format!(
            "{}CREATE SCHEMA \"{name}\"; {}",
            drop_sql(name),
            self.use_sql()
        )
    }

    fn use_sql(&self) -> String {
        format!("SET search_path TO \"{}\"", self.name)
    }

    fn initial_migration(&self, ddl: &[String]) -> (Migration, Tracking) {
        (
            Migration::with_hash("0000_schema_init", "schema_init", 0, ddl.to_vec()),
            Tracking::POSTGRES.schema(self.name.clone()),
        )
    }
}

impl Drop for TestSchema {
    fn drop(&mut self) {
        let claimed = self
            .claimed
            .iter()
            .flat_map(|claim| claim.names.iter().copied());
        let names = claimed.chain([self.name.as_str()]);
        (self.drop)(names.map(drop_sql).collect());
    }
}

fn drop_sql(schema: &str) -> String {
    format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE;")
}

fn unique_name(driver: &str) -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    format!("test_{driver}_{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// The test server: `DATABASE_URL`, or the container that `just pg-up` starts.
pub fn postgres_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "host=localhost user=postgres password=postgres dbname=drizzle_test".to_owned()
    })
}

/// The transaction-mode pooler (such as `PgBouncer`) in front of the test
/// server, when `DRIZZLE_PG_POOLER_URL` names one. Each test's handle then runs
/// through it in pooler mode, once its schema was made over a direct
/// connection.
fn pooler_url() -> Option<String> {
    std::env::var("DRIZZLE_PG_POOLER_URL").ok()
}

#[cfg(feature = "postgres-sync")]
pub mod postgres_sync_setup {
    use drizzle::postgres::sync::Drizzle;
    use postgres::{Client, NoTls};

    use super::*;

    pub fn connect(url: &str) -> Client {
        Client::connect(url, NoTls)
            .unwrap_or_else(|error| panic!("connect to PostgreSQL (`just pg-up`): {error}"))
    }

    pub fn setup_db<S: drizzle::migrations::Schema + Copy>() -> (TestDb<Drizzle<S>, TestSchema>, S)
    {
        let test_schema = TestSchema {
            name: unique_name("sync"),
            drop: |sql| {
                if let Err(error) = connect(&postgres_url()).batch_execute(&sql) {
                    eprintln!("`{sql}` failed: {error}");
                }
            },
            claimed: None,
        };
        let mut client = connect(&postgres_url());
        client
            .batch_execute(&test_schema.create_sql())
            .expect("make the test's schema");
        let ddl = S::default().create_statements().expect("schema statements");
        let (mut db, schema) = Drizzle::new(client);
        if !ddl.is_empty() {
            let (migration, tracking) = test_schema.initial_migration(&ddl);
            db.migrate(&[migration], tracking)
                .unwrap_or_else(|error| panic!("create the tables: {error}\n{ddl:#?}"));
        }
        if let Some(url) = pooler_url() {
            db = pooled(&url, &test_schema);
        }
        (TestDb::new(db, test_schema, "postgres-sync", ddl), schema)
    }

    fn pooled<S: Default>(url: &str, test_schema: &TestSchema) -> Drizzle<S> {
        let mut client = connect(url);
        client
            .batch_execute(&test_schema.use_sql())
            .expect("set the search path");
        Drizzle::new(client).0.pooler(true)
    }

    impl<S: Default> TestDb<Drizzle<S>, TestSchema> {
        /// A second handle on this test's schema in pooler mode, connected
        /// straight to the server.
        pub fn pooled(&self) -> Drizzle<S> {
            pooled(&postgres_url(), &self.database)
        }
    }
}

#[cfg(feature = "tokio-postgres")]
pub mod tokio_postgres_setup {
    use drizzle::postgres::tokio::Drizzle;
    use tokio_postgres::{Client, NoTls};

    use super::*;

    pub async fn connect(url: &str) -> Client {
        let (client, connection) = tokio_postgres::connect(url, NoTls)
            .await
            .unwrap_or_else(|error| panic!("connect to PostgreSQL (`just pg-up`): {error}"));
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                eprintln!("PostgreSQL connection failed: {error}");
            }
        });
        client
    }

    pub async fn setup_db<S: drizzle::migrations::Schema + Copy>()
    -> (TestDb<Drizzle<S>, TestSchema>, S) {
        let test_schema = TestSchema {
            name: unique_name("tokio"),
            drop: drop_schema,
            claimed: None,
        };
        let client = connect(&postgres_url()).await;
        client
            .batch_execute(&test_schema.create_sql())
            .await
            .expect("make the test's schema");
        let ddl = S::default().create_statements().expect("schema statements");
        let (mut db, schema) = Drizzle::new(client);
        if !ddl.is_empty() {
            let (migration, tracking) = test_schema.initial_migration(&ddl);
            db.migrate(&[migration], tracking)
                .await
                .unwrap_or_else(|error| panic!("create the tables: {error}\n{ddl:#?}"));
        }
        if let Some(url) = pooler_url() {
            db = pooled(&url, &test_schema).await;
        }
        (TestDb::new(db, test_schema, "tokio-postgres", ddl), schema)
    }

    /// Runs on a thread with a runtime of its own: `drop` is not asynchronous,
    /// and the test's runtime may be about to stop.
    fn drop_schema(sql: String) {
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async {
                if let Err(error) = connect(&postgres_url()).await.batch_execute(&sql).await {
                    eprintln!("`{sql}` failed: {error}");
                }
            });
        });
        let _ = dropped.join();
    }

    async fn pooled<S: Default>(url: &str, test_schema: &TestSchema) -> Drizzle<S> {
        let client = connect(url).await;
        client
            .batch_execute(&test_schema.use_sql())
            .await
            .expect("set the search path");
        Drizzle::new(client).0.pooler(true)
    }

    impl<S: Default> TestDb<Drizzle<S>, TestSchema> {
        /// A second handle on this test's schema in pooler mode, connected
        /// straight to the server.
        pub async fn pooled(&self) -> Drizzle<S> {
            pooled(&postgres_url(), &self.database).await
        }
    }
}
