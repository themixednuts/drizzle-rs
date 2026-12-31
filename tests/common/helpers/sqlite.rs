use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use drizzle_migrations::{Migration, Tracking};

use super::TestDb;

const FOREIGN_KEYS: &str = "PRAGMA foreign_keys = ON";

/// A database file, which is deleted when this is dropped.
pub struct TempFile(PathBuf);

impl Default for TempFile {
    fn default() -> Self {
        Self::new()
    }
}

impl TempFile {
    pub fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "drizzle_rs_test_{}_{}.db",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let file = Self(std::env::temp_dir().join(name));
        // An earlier process with this id may have been killed.
        file.delete();
        file
    }

    pub fn path(&self) -> &str {
        self.0.to_str().expect("a UTF-8 path")
    }

    fn delete(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path()));
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        self.delete();
    }
}

fn initial_migration(ddl: &[String]) -> Migration {
    Migration::with_hash("0000_schema_init", "schema_init", 0, ddl.to_vec())
}

#[cfg(feature = "rusqlite")]
pub mod rusqlite_setup {
    use drizzle::sqlite::rusqlite::Drizzle;

    use super::*;

    pub fn setup_db<S: drizzle::migrations::Schema + Copy>() -> (TestDb<Drizzle<S>, TempFile>, S) {
        let file = TempFile::new();
        let connection = rusqlite::Connection::open(file.path()).expect("open the database");
        connection
            .execute_batch(FOREIGN_KEYS)
            .expect("enable foreign keys");
        let ddl = S::default().create_statements().expect("schema statements");
        let (db, schema) = Drizzle::new(connection);
        if !ddl.is_empty() {
            db.migrate(&[initial_migration(&ddl)], Tracking::SQLITE)
                .unwrap_or_else(|error| panic!("create the schema: {error}\n{ddl:#?}"));
        }
        (TestDb::new(db, file, "rusqlite", ddl), schema)
    }
}

/// `libsql` and `turso` have the same API as far as it is needed here.
#[cfg(any(feature = "libsql", feature = "turso"))]
macro_rules! async_setup {
    ($driver:ident $($option:tt)*) => {
        use drizzle::sqlite::$driver::Drizzle;

        use super::*;

        pub async fn setup_db<S: drizzle::migrations::Schema + Copy>()
        -> (TestDb<Drizzle<S>, TempFile>, S) {
            let file = TempFile::new();
            let connection = $driver::Builder::new_local(file.path())
                $($option)*
                .build()
                .await
                .expect("open the database")
                .connect()
                .expect("connect to the database");
            connection
                .execute(FOREIGN_KEYS, ())
                .await
                .expect("enable foreign keys");
            let ddl = S::default().create_statements().expect("schema statements");
            #[allow(unused_mut, reason = "only turso migrates through `&mut`")]
            let (mut db, schema) = Drizzle::new(connection);
            if !ddl.is_empty() {
                db.migrate(&[initial_migration(&ddl)], Tracking::SQLITE)
                    .await
                    .unwrap_or_else(|error| panic!("create the schema: {error}\n{ddl:#?}"));
            }
            (TestDb::new(db, file, stringify!($driver), ddl), schema)
        }
    };
}

#[cfg(feature = "libsql")]
pub mod libsql_setup {
    async_setup!(libsql);
}

#[cfg(feature = "turso")]
pub mod turso_setup {
    async_setup!(turso.experimental_generated_columns(true));
}
