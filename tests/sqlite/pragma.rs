//! `db.pragma(..)` and `tx.pragma(..)` against each driver.

#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use std::time::Duration;

use crate::common::schema::sqlite::SimpleSchema;
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::pragma::{self, CacheSize, Encoding, JournalMode, Pragma, Synchronous};

#[drizzle::test]
fn settings_read_back_their_own_type(db: &mut TestDb<SimpleSchema>) {
    assert!(result!(db.pragma(pragma::FOREIGN_KEYS.set(true))).unwrap());
    assert!(result!(db.pragma(pragma::FOREIGN_KEYS.get())).unwrap());
    assert!(!result!(db.pragma(pragma::FOREIGN_KEYS.set(false))).unwrap());

    assert_eq!(
        result!(db.pragma(pragma::SYNCHRONOUS.set(Synchronous::Normal))).unwrap(),
        Synchronous::Normal
    );
    assert_eq!(
        result!(db.pragma(pragma::CACHE_SIZE.set(CacheSize::Kibibytes(4000)))).unwrap(),
        CacheSize::Kibibytes(4000)
    );
    assert_eq!(
        result!(db.pragma(pragma::BUSY_TIMEOUT.set(Duration::from_millis(1500)))).unwrap(),
        Duration::from_millis(1500)
    );
    assert_eq!(
        result!(db.pragma(pragma::USER_VERSION.set(-7))).unwrap(),
        -7
    );
    assert_eq!(
        result!(db.pragma(pragma::ENCODING.get())).unwrap(),
        Encoding::Utf8
    );
}

/// Setting one value, another, then the first again repeats the same SQL. A
/// driver that reuses the prepared statement must still apply it.
#[drizzle::test]
fn repeated_settings_are_applied_again(db: &mut TestDb<SimpleSchema>) {
    for millis in [100, 200, 100, 100, 300, 100] {
        let timeout = Duration::from_millis(millis);
        assert_eq!(
            result!(db.pragma(pragma::BUSY_TIMEOUT.set(timeout))).unwrap(),
            timeout
        );
        assert_eq!(
            result!(db.pragma(pragma::BUSY_TIMEOUT.get())).unwrap(),
            timeout
        );
    }
}

#[drizzle::test]
fn tables_are_described(db: &mut TestDb<SimpleSchema>) {
    result!(db.execute(drizzle::sql!(
        "CREATE TABLE \"or\"\"der\" (id INTEGER PRIMARY KEY, state TEXT NOT NULL DEFAULT 'new', note)"
    ))).unwrap();

    let columns = result!(db.pragma(pragma::table_info("or\"der"))).unwrap();
    let summary: Vec<_> = columns
        .iter()
        .map(|column| {
            (
                column.position,
                column.name.as_str(),
                column.declared_type.as_str(),
                column.not_null,
                column.default.as_deref(),
                column.primary_key,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (0, "id", "INTEGER", false, None, Some(1)),
            (1, "state", "TEXT", true, Some("'new'"), None),
            (2, "note", "", false, None, None),
        ]
    );
    assert!(
        result!(db.pragma(pragma::table_info("missing")))
            .unwrap()
            .is_empty()
    );
    assert!(
        result!(db.pragma(pragma::integrity_check()))
            .unwrap()
            .is_empty()
    );
    assert!(result!(db.pragma(pragma::PAGE_SIZE.get())).unwrap() >= 512);
}

#[drizzle::test]
fn transactions_run_pragmas(db: &mut TestDb<SimpleSchema>) {
    let version = result!(db.transaction(SQLiteTransactionType::Deferred, |tx| {
        let columns = result!(tx.pragma(pragma::table_info("simple")))?;
        assert_eq!(columns[0].name, "id");
        result!(tx.pragma(pragma::USER_VERSION.set(12)))
    }))
    .unwrap();
    assert_eq!(version, 12);
    assert_eq!(result!(db.pragma(pragma::USER_VERSION.get())).unwrap(), 12);
}

/// These return a row when they change the setting, which the drivers'
/// `execute` refuses after SQLite has already made the change.
#[drizzle::test]
fn untyped_pragmas_execute(db: &mut TestDb<SimpleSchema>) {
    result!(db.execute(Pragma::BusyTimeout(250))).unwrap();
    assert_eq!(
        result!(db.pragma(pragma::BUSY_TIMEOUT.get())).unwrap(),
        Duration::from_millis(250)
    );
    result!(db.execute(Pragma::JournalMode(JournalMode::Wal))).unwrap();
    result!(db.execute(Pragma::query("user_version"))).unwrap();

    result!(db.transaction(SQLiteTransactionType::Deferred, |tx| {
        result!(tx.execute(Pragma::BusyTimeout(350)))?;
        Ok(())
    }))
    .unwrap();
    assert_eq!(
        result!(db.pragma(pragma::BUSY_TIMEOUT.get())).unwrap(),
        Duration::from_millis(350)
    );

    let rows = result!(db.pragma(Pragma::table_info("simple"))).unwrap();
    assert_eq!(rows[0].get::<String>(1).unwrap(), "id");
    assert!(rows[0].get::<String>(99).is_err());
}

#[cfg(feature = "rusqlite")]
mod rusqlite {
    use super::*;
    use drizzle::sqlite::pragma::{
        AutoVacuum, CacheSpill, ColumnKind, IndexOrigin, LockingMode, SecureDelete, TempStore,
        WalCheckpointMode,
    };
    use drizzle::sqlite::rusqlite::Drizzle;

    fn on_disk() -> (tempfile::TempDir, Drizzle) {
        let dir = tempfile::tempdir().unwrap();
        let conn = ::rusqlite::Connection::open(dir.path().join("test.db")).unwrap();
        let (db, ()) = Drizzle::new(conn);
        (dir, db)
    }

    /// Changes each setting to two values on the handle and in a transaction.
    /// A value that does not read back means the setting's type, name or
    /// scope is wrong.
    #[test]
    fn every_setting_changes_where_it_is_allowed() -> drizzle::Result<()> {
        macro_rules! check {
            ($($setting:ident: $first:expr, $second:expr;)+) => {$(
                let (_dir, mut db) = on_disk();
                for value in [$first, $second] {
                    assert_eq!(db.pragma(pragma::$setting.set(value))?, value, stringify!($setting));
                    assert_eq!(db.pragma(pragma::$setting.get())?, value, stringify!($setting));
                }
                db.transaction(SQLiteTransactionType::Immediate, |tx| {
                    for value in [$first, $second] {
                        assert_eq!(
                            tx.pragma(pragma::$setting.set(value))?, value,
                            "{} in a transaction", stringify!($setting)
                        );
                    }
                    Ok(())
                })?;
            )+};
        }

        check! {
            ANALYSIS_LIMIT: 100, 0;
            APPLICATION_ID: 7, -7;
            AUTO_VACUUM: AutoVacuum::Full, AutoVacuum::Incremental;
            AUTOMATIC_INDEX: false, true;
            BUSY_TIMEOUT: Duration::from_secs(3), Duration::ZERO;
            CACHE_SIZE: CacheSize::Pages(100), CacheSize::Kibibytes(100);
            CACHE_SPILL: CacheSpill::Enabled(false), CacheSpill::Pages(5000);
            CELL_SIZE_CHECK: true, false;
            CHECKPOINT_FULLFSYNC: true, false;
            DEFER_FOREIGN_KEYS: true, false;
            FULLFSYNC: true, false;
            IGNORE_CHECK_CONSTRAINTS: true, false;
            JOURNAL_SIZE_LIMIT: 4096, -1;
            LEGACY_ALTER_TABLE: true, false;
            LOCKING_MODE: LockingMode::Exclusive, LockingMode::Normal;
            MAX_PAGE_COUNT: 5000, 4_294_967_294;
            MMAP_SIZE: 65536, 0;
            QUERY_ONLY: true, false;
            READ_UNCOMMITTED: true, false;
            RECURSIVE_TRIGGERS: true, false;
            REVERSE_UNORDERED_SELECTS: true, false;
            SECURE_DELETE: SecureDelete::On, SecureDelete::Fast;
            THREADS: 2, 0;
            TRUSTED_SCHEMA: false, true;
            USER_VERSION: 7, -7;
            WAL_AUTOCHECKPOINT: 50, 0;
        }

        macro_rules! check_handle {
            ($($setting:ident: $($value:expr),+;)+) => {$(
                let (_dir, db) = on_disk();
                for value in [$($value),+] {
                    assert_eq!(db.pragma(pragma::$setting.set(value))?, value, stringify!($setting));
                }
            )+};
        }

        check_handle! {
            ENCODING: Encoding::Utf16Le, Encoding::Utf16Be, Encoding::Utf8;
            FOREIGN_KEYS: true, false;
            JOURNAL_MODE: JournalMode::Wal, JournalMode::Delete, JournalMode::Truncate,
                JournalMode::Persist, JournalMode::Memory, JournalMode::Off;
            PAGE_SIZE: 8192, 1024;
            SYNCHRONOUS: Synchronous::Off, Synchronous::Normal, Synchronous::Full, Synchronous::Extra;
            TEMP_STORE: TempStore::File, TempStore::Memory, TempStore::Default;
            AUTO_VACUUM: AutoVacuum::None, AutoVacuum::Full;
        }

        // The heap limits belong to the whole process, so only read them.
        let (_dir, db) = on_disk();
        assert_eq!(db.pragma(pragma::HARD_HEAP_LIMIT.get())?, 0);
        assert_eq!(db.pragma(pragma::SOFT_HEAP_LIMIT.get())?, 0);
        Ok(())
    }

    /// The reason these settings are marked `OutsideTransaction`.
    #[test]
    fn outside_transaction_settings_do_not_change_inside_one() -> drizzle::Result<()> {
        for (change, setting) in [
            (Pragma::ForeignKeys(true), "foreign_keys"),
            (Pragma::JournalMode(JournalMode::Wal), "journal_mode"),
            (Pragma::Synchronous(Synchronous::Off), "synchronous"),
            (Pragma::TempStore(TempStore::Memory), "temp_store"),
        ] {
            let (_dir, mut db) = on_disk();
            db.pragma(pragma::FOREIGN_KEYS.set(false))?;
            db.execute(drizzle::sql!("CREATE TABLE t (id INTEGER)"))?;
            // `temp_store` is fixed only once the temporary database is open.
            db.execute(drizzle::sql!("CREATE TEMP TABLE scratch (id INTEGER)"))?;
            db.transaction(SQLiteTransactionType::Immediate, |tx| {
                let read = || -> ::rusqlite::types::Value {
                    tx.inner()
                        .query_row(&format!("PRAGMA {setting}"), [], |row| row.get(0))
                        .unwrap()
                };
                let before = read();
                let _ = tx.execute(change);
                assert_eq!(before, read(), "{setting} changed inside a transaction");
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn a_change_that_did_not_happen_is_reported() -> drizzle::Result<()> {
        let (db, ()) = Drizzle::<()>::new(::rusqlite::Connection::open_in_memory()?);
        assert_eq!(
            db.pragma(pragma::JOURNAL_MODE.set(JournalMode::Wal))?,
            JournalMode::Memory
        );
        Ok(())
    }

    #[test]
    fn durations_and_sizes_stay_in_range() -> drizzle::Result<()> {
        let (_dir, db) = on_disk();
        let cap = Duration::from_millis(i32::MAX.unsigned_abs().into());
        for (asked, stored) in [
            (Duration::from_nanos(1), Duration::from_millis(1)),
            (Duration::from_micros(1500), Duration::from_millis(2)),
            (Duration::MAX, cap),
        ] {
            assert_eq!(db.pragma(pragma::BUSY_TIMEOUT.set(asked))?, stored);
        }
        assert_eq!(
            db.pragma(pragma::CACHE_SIZE.set(CacheSize::Kibibytes(u32::MAX)))?,
            CacheSize::Kibibytes(i32::MAX.unsigned_abs())
        );
        Ok(())
    }

    #[test]
    fn schema_functions_decode_every_row() -> drizzle::Result<()> {
        let (_dir, db) = on_disk();
        for sql in [
            "CREATE TABLE parent (a INTEGER, b INTEGER, PRIMARY KEY (b, a)) WITHOUT ROWID",
            "CREATE TABLE \"child table\" (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER UNIQUE,
                sum INTEGER GENERATED ALWAYS AS (a + b) VIRTUAL,
                kept INTEGER GENERATED ALWAYS AS (a * b) STORED,
                other INTEGER REFERENCES parent ON DELETE CASCADE,
                FOREIGN KEY (b, a) REFERENCES parent (b, a) ON UPDATE SET NULL)",
            "CREATE INDEX by_expr ON \"child table\" (a, a + b) WHERE a > 0",
        ] {
            db.execute(drizzle::core::SQL::raw(sql))?;
        }

        let kinds: Vec<_> = db
            .pragma(pragma::table_xinfo("child table"))?
            .into_iter()
            .map(|column| column.kind)
            .collect();
        assert_eq!(
            kinds[3..5],
            [ColumnKind::VirtualGenerated, ColumnKind::StoredGenerated]
        );
        assert_eq!(db.pragma(pragma::table_info("child table"))?.len(), 4);

        let key: Vec<_> = db
            .pragma(pragma::table_info("parent"))?
            .into_iter()
            .map(|column| (column.name, column.primary_key))
            .collect();
        assert_eq!(key, [("a".into(), Some(2)), ("b".into(), Some(1))]);

        let tables = db.pragma(pragma::table_list())?;
        let parent = tables.iter().find(|table| table.name == "parent").unwrap();
        assert!(parent.without_rowid && !parent.strict && parent.kind == "table");
        let child = tables
            .iter()
            .find(|table| table.name == "child table")
            .unwrap();
        assert_eq!(child.columns, 6);

        let indexes = db.pragma(pragma::index_list("child table"))?;
        let by_expr = indexes
            .iter()
            .find(|index| index.name == "by_expr")
            .unwrap();
        assert!(by_expr.partial && !by_expr.unique);
        assert_eq!(by_expr.origin, IndexOrigin::CreateIndex);
        assert!(
            indexes
                .iter()
                .any(|index| index.origin == IndexOrigin::Unique && index.unique)
        );
        assert_eq!(
            db.pragma(pragma::index_list("parent"))?[0].origin,
            IndexOrigin::PrimaryKey
        );
        let columns: Vec<_> = db
            .pragma(pragma::index_info("by_expr"))?
            .into_iter()
            .map(|column| (column.position, column.name))
            .collect();
        assert_eq!(columns, [(0, Some("a".into())), (1, None)]);

        let keys = db.pragma(pragma::foreign_key_list("child table"))?;
        let implicit = keys.iter().find(|key| key.from == "other").unwrap();
        assert_eq!(
            (implicit.to.as_deref(), &*implicit.on_delete),
            (None, "CASCADE")
        );
        let composite: Vec<_> = keys
            .iter()
            .filter(|key| key.on_update == "SET NULL")
            .map(|key| (key.position, key.from.as_str(), key.to.as_deref()))
            .collect();
        assert_eq!(composite, [(0, "b", Some("b")), (1, "a", Some("a"))]);
        Ok(())
    }

    #[test]
    fn foreign_key_violations_are_listed() -> drizzle::Result<()> {
        let (_dir, db) = on_disk();
        db.pragma(pragma::FOREIGN_KEYS.set(false))?;
        db.execute(drizzle::sql!("CREATE TABLE p (id INTEGER PRIMARY KEY)"))?;
        db.execute(drizzle::sql!(
            "CREATE TABLE \"c d\" (p INTEGER REFERENCES p (id))"
        ))?;
        assert!(db.pragma(pragma::foreign_key_check())?.is_empty());
        db.execute(drizzle::sql!(
            "INSERT INTO \"c d\" (rowid, p) VALUES (5, 9)"
        ))?;

        for found in [
            db.pragma(pragma::foreign_key_check())?,
            db.pragma(pragma::foreign_key_check_table("c d"))?,
        ] {
            assert_eq!(found.len(), 1);
            assert_eq!((&*found[0].table, &*found[0].references), ("c d", "p"));
            assert_eq!((found[0].rowid, found[0].foreign_key), (Some(5), 0));
        }
        Ok(())
    }

    #[test]
    fn deferred_foreign_keys_are_checked_at_commit() -> drizzle::Result<()> {
        let (_dir, mut db) = on_disk();
        db.pragma(pragma::FOREIGN_KEYS.set(true))?;
        db.execute(drizzle::sql!("CREATE TABLE p (id INTEGER PRIMARY KEY)"))?;
        db.execute(drizzle::sql!(
            "CREATE TABLE c (p INTEGER REFERENCES p (id))"
        ))?;
        db.transaction(SQLiteTransactionType::Deferred, |tx| {
            tx.pragma(pragma::DEFER_FOREIGN_KEYS.set(true))?;
            tx.execute(drizzle::sql!("INSERT INTO c VALUES (1)"))?;
            tx.execute(drizzle::sql!("INSERT INTO p VALUES (1)"))
        })?;
        assert!(!db.pragma(pragma::DEFER_FOREIGN_KEYS.get())?);
        Ok(())
    }

    #[test]
    fn maintenance_does_its_work() -> drizzle::Result<()> {
        let (_dir, db) = on_disk();
        let outside_wal = db.pragma(pragma::wal_checkpoint(WalCheckpointMode::Passive))?;
        assert_eq!((outside_wal.busy, outside_wal.wal_pages), (false, None));

        db.pragma(pragma::AUTO_VACUUM.set(AutoVacuum::Incremental))?;
        db.pragma(pragma::JOURNAL_MODE.set(JournalMode::Wal))?;
        db.execute(drizzle::sql!("CREATE TABLE t (body BLOB)"))?;
        db.execute(drizzle::sql!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200)
             INSERT INTO t SELECT zeroblob(3000) FROM n"
        ))?;
        db.execute(drizzle::sql!("DELETE FROM t"))?;

        let free = db.pragma(pragma::freelist_count())?;
        assert!(free > 100, "{free}");
        db.pragma(pragma::incremental_vacuum(Some(50)))?;
        assert_eq!(db.pragma(pragma::freelist_count())?, free - 50);
        db.pragma(pragma::incremental_vacuum(None))?;
        assert_eq!(db.pragma(pragma::freelist_count())?, 0);

        let checkpoint = db.pragma(pragma::wal_checkpoint(WalCheckpointMode::Truncate))?;
        assert_eq!((checkpoint.busy, checkpoint.wal_pages), (false, Some(0)));

        db.pragma(pragma::optimize())?;
        db.pragma(pragma::shrink_memory())?;
        assert!(db.pragma(pragma::quick_check())?.is_empty());
        assert!(!db.pragma(pragma::compile_options())?.is_empty());
        let databases = db.pragma(pragma::database_list())?;
        assert_eq!(databases[0].name, "main");
        assert!(
            databases[0]
                .file
                .as_deref()
                .is_some_and(|file| file.ends_with("test.db"))
        );
        Ok(())
    }
}

/// `execute` keeps its last statement and `pragma` does not use it. SQLite
/// applies this PRAGMA while preparing it, and must do so again here.
#[cfg(feature = "libsql")]
#[tokio::test]
async fn libsql_applies_a_cached_pragma_again() -> drizzle::Result<()> {
    let conn = libsql::Builder::new_local(":memory:")
        .build()
        .await?
        .connect()?;
    let (db, ()) = drizzle::sqlite::libsql::Drizzle::<()>::new(conn);
    db.execute(Pragma::BusyTimeout(100)).await?;
    db.pragma(pragma::BUSY_TIMEOUT.set(Duration::from_millis(200)))
        .await?;
    db.execute(Pragma::BusyTimeout(100)).await?;
    assert_eq!(
        db.pragma(pragma::BUSY_TIMEOUT.get()).await?,
        Duration::from_millis(100)
    );
    Ok(())
}
