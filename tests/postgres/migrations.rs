use drizzle::core::SQL;
use drizzle::postgres::prelude::*;
use drizzle_migrations::{Migration, Migrations, Tracking};

#[cfg(feature = "postgres-sync")]
use crate::common::helpers::postgres_url;

/// For the tests that start without tables.
#[derive(PostgresSchema)]
struct Empty {}

/// The number of tables with this name in the test's schema.
fn tables_named(name: &str) -> SQL<'static, PostgresValue<'static>> {
    SQL::raw(format!(
        "SELECT count(*) FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_name = '{name}'"
    ))
}

fn indexes_named(names: &str) -> SQL<'static, PostgresValue<'static>> {
    SQL::raw(format!(
        "SELECT indexname::text FROM pg_indexes \
         WHERE schemaname = current_schema() AND indexname LIKE '{names}' ORDER BY indexname"
    ))
}

fn tracking_columns() -> SQL<'static, PostgresValue<'static>> {
    SQL::raw(
        "SELECT column_name::text FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = '__drizzle_migrations' \
         ORDER BY ordinal_position",
    )
}

// =============================================================================
// Tracking
// =============================================================================

fn first_migration() -> Migration {
    Migration::with_hash(
        "20230331141203_runtime_first",
        "runtime_hash_a",
        1_680_271_923_000,
        vec!["CREATE TABLE runtime_a (id INTEGER PRIMARY KEY)".to_owned()],
    )
}

/// Made in the same second as [`first_migration`].
fn second_migration() -> Migration {
    Migration::with_hash(
        "20230331141203_runtime_second",
        "runtime_hash_b",
        1_680_271_923_000,
        vec!["CREATE TABLE runtime_b (id INTEGER PRIMARY KEY)".to_owned()],
    )
}

/// The tracking table before it had `name` and `applied_at`, with one row.
fn legacy_tracking_table(hash: &str, created_at: i64) -> [String; 2] {
    [
        "CREATE TABLE __drizzle_migrations \
             (id SERIAL PRIMARY KEY, hash TEXT NOT NULL, created_at BIGINT)"
            .to_owned(),
        format!(
            "INSERT INTO __drizzle_migrations (hash, created_at) VALUES ('{hash}', {created_at})"
        ),
    ]
}

/// The name identifies a migration, not when it was made.
#[drizzle::test]
fn migrations_made_in_the_same_second_both_run(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    result!(db.migrate(&[first_migration()], tracking.clone()))?;
    let both = [first_migration(), second_migration()];
    result!(db.migrate(&both, tracking))?;

    let applied: Vec<String> = db.all(SQL::raw(
        "SELECT name FROM __drizzle_migrations ORDER BY id",
    ));
    assert_eq!(applied, both.each_ref().map(Migration::tag));
    let made: Option<i64> = db.get(tables_named("runtime_b"));
    assert_eq!(made, Some(1));
}

#[drizzle::test]
fn a_legacy_tracking_table_is_upgraded(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    for statement in legacy_tracking_table("runtime_hash_a", 1_680_271_923_000) {
        db.execute(SQL::raw(statement));
    }
    result!(db.migrate(&[first_migration()], tracking))?;

    let columns: Vec<String> = db.all(tracking_columns());
    assert_eq!(columns, ["id", "hash", "created_at", "name", "applied_at"]);
    // Without `applied_at` it would look interrupted.
    let upgraded: Vec<(String, bool)> = db.all(SQL::raw(
        "SELECT name, applied_at IS NOT NULL FROM __drizzle_migrations",
    ));
    assert_eq!(upgraded, [(first_migration().tag().to_owned(), true)]);
    let made: Option<i64> = db.get(tables_named("runtime_a"));
    assert_eq!(made, Some(0), "it was applied before");
}

#[drizzle::test]
fn a_legacy_row_is_matched_by_its_hash(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    for statement in legacy_tracking_table("runtime_hash_b", 1_680_271_923_000) {
        db.execute(SQL::raw(statement));
    }
    let both = [first_migration(), second_migration()];
    result!(db.migrate(&both, tracking))?;

    let applied: Vec<String> = db.all(SQL::raw(
        "SELECT name FROM __drizzle_migrations ORDER BY id",
    ));
    assert_eq!(applied, [both[1].tag(), both[0].tag()]);
}

#[drizzle::test]
fn a_legacy_row_without_a_migration_is_an_error(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    for statement in legacy_tracking_table("unknown_hash", 1_680_271_924_000) {
        db.execute(SQL::raw(statement));
    }
    let error = result!(db.migrate(&[first_migration()], tracking))
        .expect_err("no migration has the row's hash");
    assert!(
        error.to_string().contains("do not match local migrations"),
        "{error}"
    );
    let columns: Vec<String> = db.all(tracking_columns());
    assert_eq!(columns, ["id", "hash", "created_at"]);
}

/// The upgrade of older versions was not one transaction, so it could stop
/// after it added `name`.
#[drizzle::test]
fn a_half_upgraded_tracking_table_is_finished(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    for statement in legacy_tracking_table("runtime_hash_a", 1_680_271_923_456) {
        db.execute(SQL::raw(statement));
    }
    db.execute(SQL::raw(
        "ALTER TABLE __drizzle_migrations ADD COLUMN name TEXT",
    ));
    let outcome = result!(db.migrate(&[first_migration()], tracking))?;
    assert!(outcome.is_up_to_date(), "{outcome:?}");

    let columns: Vec<String> = db.all(tracking_columns());
    assert_eq!(columns, ["id", "hash", "created_at", "name", "applied_at"]);
    let upgraded: Vec<(String, bool)> = db.all(SQL::raw(
        "SELECT name, applied_at IS NOT NULL FROM __drizzle_migrations",
    ));
    assert_eq!(upgraded, [(first_migration().tag().to_owned(), true)]);
}

/// When a statement of the upgrade fails, none of them stay.
#[drizzle::test]
fn the_upgrade_of_a_legacy_tracking_table_is_atomic(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    for statement in legacy_tracking_table("runtime_hash_a", 1_680_271_923_000) {
        db.execute(SQL::raw(statement));
    }
    // It fails when the rows are filled in, after the columns were added.
    db.execute(SQL::raw(
        "CREATE FUNCTION reject_update() RETURNS trigger LANGUAGE plpgsql \
         AS $$ BEGIN RAISE EXCEPTION 'backfill rejected'; END $$",
    ));
    db.execute(SQL::raw(
        "CREATE TRIGGER reject_update BEFORE UPDATE ON __drizzle_migrations \
         FOR EACH ROW EXECUTE FUNCTION reject_update()",
    ));
    let error =
        result!(db.migrate(&[first_migration()], tracking)).expect_err("the trigger raises");
    assert!(error.to_string().contains("backfill rejected"), "{error}");
    let columns: Vec<String> = db.all(tracking_columns());
    assert_eq!(columns, ["id", "hash", "created_at"]);
}

/// drizzle-orm's upgrade of the table (`up-migrations/pg.ts`) writes
/// `applied_at = NULL`. Those rows are applied, not interrupted.
#[drizzle::test]
fn rows_upgraded_by_drizzle_orm_are_applied(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let both = [first_migration(), second_migration()];
    let [table, row] = legacy_tracking_table(both[0].hash(), 1_704_067_200_000);
    for statement in [
        table,
        row,
        "ALTER TABLE __drizzle_migrations ADD COLUMN IF NOT EXISTS name text".to_owned(),
        "ALTER TABLE __drizzle_migrations \
             ADD COLUMN IF NOT EXISTS applied_at timestamp with time zone DEFAULT now()"
            .to_owned(),
        format!(
            "UPDATE __drizzle_migrations SET name = '{}', applied_at = NULL",
            both[0].tag()
        ),
    ] {
        db.execute(SQL::raw(statement));
    }
    let outcome = result!(db.migrate(&both, tracking.clone()))?;
    assert_eq!(outcome.applied_tags(), [both[1].tag()]);
    let outcome = result!(db.migrate(&both, tracking))?;
    assert!(outcome.is_up_to_date());
}

/// Concurrent first runs used to race on `CREATE SCHEMA IF NOT EXISTS`
/// before taking the advisory lock. While they waited for the lock, a
/// `CREATE INDEX CONCURRENTLY` of its owner waited for them.
#[cfg(feature = "postgres-sync")]
#[test]
fn postgres_sync_concurrent_first_runs_apply_each_migration_once() {
    use crate::common::helpers::postgres_sync_setup::{connect, setup_db};

    let (db, _) = setup_db::<Empty>();
    let schema_name = &db.database.name;
    let tracking_schema = format!("{schema_name}_tracking");
    let mut admin = connect(&postgres_url());

    for round in 0..5 {
        admin
            .batch_execute(&format!(
                "DROP SCHEMA IF EXISTS \"{tracking_schema}\" CASCADE"
            ))
            .expect("reset tracking schema");
        let table = format!("\"{schema_name}\".concurrent_first_{round}");
        let migrations = [
            Migration::new(
                "20240101000000_concurrent_first",
                // Enough rows that the others are waiting before the index is
                // built.
                &format!("CREATE TABLE {table} AS SELECT generate_series(1, 200000) AS id;"),
            ),
            Migration::new(
                "20240102000000_concurrent_index",
                &format!("CREATE INDEX CONCURRENTLY ON {table} (id);"),
            ),
        ];
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
        let handles = (0..6)
            .map(|_| {
                let barrier = barrier.clone();
                let migrations = migrations.clone();
                let tracking_schema = tracking_schema.clone();
                std::thread::spawn(move || {
                    let client = connect(&postgres_url());
                    let (mut db, ()) = drizzle::postgres::sync::Drizzle::new(client);
                    barrier.wait();
                    db.migrate(&migrations, Tracking::POSTGRES.schema(tracking_schema))
                        .map(|outcome| outcome.applied_count())
                        .map_err(|error| error.to_string())
                })
            })
            .collect::<Vec<_>>();
        let results = handles
            .into_iter()
            .map(|handle| handle.join().expect("migrate thread"))
            .collect::<Vec<_>>();
        let applied: usize = results
            .iter()
            .map(|result| *result.as_ref().unwrap_or_else(|error| panic!("{error}")))
            .sum();
        assert_eq!(applied, 2, "exactly one runner applies each migration");
        let valid: Vec<bool> = admin
            .query(
                "SELECT indisvalid FROM pg_index WHERE indrelid = to_regclass($1)",
                &[&table],
            )
            .expect("read the index")
            .iter()
            .map(|row| row.get(0))
            .collect();
        assert_eq!(valid, [true]);
    }

    admin
        .batch_execute(&format!(
            "DROP SCHEMA IF EXISTS \"{tracking_schema}\" CASCADE"
        ))
        .expect("drop tracking schema");
}

// =============================================================================
// Statements
// =============================================================================

/// What is between two breakpoints runs whole, as in drizzle-orm, and an error
/// has the server's message.
#[drizzle::test]
fn a_chunk_can_have_several_statements(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let chunked = Migration::new(
        "20240101000000_chunked",
        "CREATE TABLE chunk_a (id INTEGER);\n\
         CREATE TABLE chunk_b (id INTEGER);\n\
         --> statement-breakpoint\n\
         INSERT INTO chunk_b VALUES (E'1');",
    );
    assert_eq!(chunked.statements().len(), 2);
    result!(db.migrate(std::slice::from_ref(&chunked), tracking.clone()))?;

    let broken = Migration::new(
        "20240102000000_broken",
        "INSERT INTO missing_table VALUES (1);",
    );
    let error = result!(db.migrate(&[chunked, broken], tracking))
        .expect_err("the table does not exist")
        .to_string();
    for part in ["20240102000000_broken", "missing_table", "does not exist"] {
        assert!(error.contains(part), "{error}");
    }
}

/// `CREATE INDEX CONCURRENTLY` cannot run in a transaction, also when it is
/// after a comment or shares a chunk with other statements.
#[drizzle::test]
fn concurrent_indexes_run_outside_of_a_transaction(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let migration = Migration::new(
        "20260801000000_concurrent",
        "CREATE TABLE items (id INTEGER PRIMARY KEY, a TEXT, b TEXT);\n\
         --> statement-breakpoint\n\
         -- speeds up lookups by a\n\
         CREATE INDEX CONCURRENTLY items_a_idx ON items (a);\n\
         --> statement-breakpoint\n\
         COMMENT ON TABLE items IS 'items';\n\
         CREATE INDEX CONCURRENTLY items_b_idx ON items (b);",
    );
    assert!(migration.has_postgres_concurrent_index());
    let outcome = result!(db.migrate(std::slice::from_ref(&migration), tracking.clone()))?;
    assert_eq!(outcome.applied_tags(), [migration.tag()]);

    let indexes: Vec<String> = db.all(indexes_named("items_%_idx"));
    assert_eq!(indexes, ["items_a_idx", "items_b_idx"]);
    let unfinished: Option<i64> = db.get(SQL::raw(
        "SELECT count(*) FROM __drizzle_migrations WHERE applied_at IS NULL",
    ));
    assert_eq!(unfinished, Some(0));

    let outcome = result!(db.migrate(&[migration], tracking))?;
    assert!(outcome.is_up_to_date());
}

// =============================================================================
// Interrupted migrations
// =============================================================================
//
// A migration outside of a transaction can stop between two statements. Its
// row then has no `applied_at`: `migrate` refuses to go on from there, and
// `migrate_with_repair` runs the rest.

/// What a killed process leaves: the row that the migration started, and the
/// effect of its first `count` statements.
fn interrupted(migration: &Migration, tracking: Tracking, count: usize) -> Vec<String> {
    let set = Migrations::with_tracking(
        vec![migration.clone()],
        drizzle_types::Dialect::PostgreSQL,
        tracking,
    );
    let mut statements = Vec::from_iter(set.create_schema_sql());
    statements.push(set.create_table_sql());
    statements.push(set.record_migration_started_sql(migration));
    statements.extend_from_slice(&migration.statements()[..count]);
    statements
}

#[drizzle::test]
fn an_interrupted_migration_is_repaired(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let migration = Migration::new(
        "20260801000001_interrupted",
        "CREATE TABLE repair_items (id INTEGER PRIMARY KEY, label TEXT);\n\
         --> statement-breakpoint\n\
         CREATE INDEX CONCURRENTLY repair_items_label_idx ON repair_items (label);",
    );
    for statement in interrupted(&migration, tracking.clone(), 1) {
        db.execute(SQL::raw(statement));
    }

    let error = result!(db.migrate(std::slice::from_ref(&migration), tracking.clone()))
        .expect_err("the migration was interrupted")
        .to_string();
    for part in [migration.tag(), "interrupted mid-apply", "--repair"] {
        assert!(error.contains(part), "{error}");
    }

    let outcome =
        result!(db.migrate_with_repair(std::slice::from_ref(&migration), tracking.clone()))?;
    assert_eq!(outcome.applied_tags(), [migration.tag()]);
    let indexes: Vec<String> = db.all(indexes_named("repair_items_label_idx"));
    assert_eq!(indexes.len(), 1);

    let outcome = result!(db.migrate(&[migration], tracking))?;
    assert!(outcome.is_up_to_date(), "{outcome:?}");
}

/// A concurrent build that fails leaves an index that is not valid, which
/// repair does not take for the finished one.
#[drizzle::test]
fn a_repair_refuses_an_index_that_was_not_finished(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let create =
        "CREATE UNIQUE INDEX CONCURRENTLY unfinished_items_label_idx ON unfinished_items (label)";
    db.execute(SQL::raw("CREATE TABLE unfinished_items (label TEXT)"));
    db.execute(SQL::raw("INSERT INTO unfinished_items VALUES ('a'), ('a')"));
    let migration = Migration::new("20260801000003_unfinished", create);
    let error = result!(db.migrate(std::slice::from_ref(&migration), tracking.clone()))
        .expect_err("two rows have the same label")
        .to_string();
    assert!(error.contains(migration.tag()), "{error}");

    let error = result!(db.migrate(std::slice::from_ref(&migration), tracking.clone()))
        .expect_err("the index is still there")
        .to_string();
    assert!(error.contains("interrupted mid-apply"), "{error}");

    let error = result!(db.migrate_with_repair(std::slice::from_ref(&migration), tracking.clone()))
        .expect_err("the index is not valid")
        .to_string();
    assert!(error.contains("drop it, then repair again"), "{error}");

    db.execute(SQL::raw("DROP INDEX unfinished_items_label_idx"));
    db.execute(SQL::raw("DELETE FROM unfinished_items"));
    let outcome = result!(db.migrate_with_repair(&[migration], tracking))?;
    assert_eq!(outcome.applied_tags().len(), 1);
}

/// A concurrent build that never started leaves nothing to repair.
#[drizzle::test]
fn an_index_on_a_missing_table_needs_no_repair(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let migration = Migration::new(
        "20260801000004_absent",
        "CREATE INDEX CONCURRENTLY absent_id_idx ON absent (id);",
    );
    let outcome = result!(db.migrate(std::slice::from_ref(&migration), tracking.clone()));
    assert!(outcome.is_err(), "the table is missing");

    db.execute(SQL::raw("CREATE TABLE absent (id INTEGER)"));
    let outcome = result!(db.migrate(&[migration], tracking))?;
    assert_eq!(outcome.applied_tags().len(), 1);
}

/// The database names the index, and an index of another table does not
/// count.
#[drizzle::test]
fn an_unfinished_index_without_a_name_needs_repair(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    let index_on = |table: &str| {
        Migration::new(
            "20260801000005_unnamed",
            &format!("CREATE UNIQUE INDEX CONCURRENTLY ON {table} (id);"),
        )
    };
    db.execute(SQL::raw(
        "CREATE TABLE twins AS SELECT 1 AS id UNION ALL SELECT 1",
    ));
    // It leaves an index that is not valid.
    result!(db.execute(SQL::raw("CREATE UNIQUE INDEX CONCURRENTLY ON twins (id)")))
        .expect_err("the rows are not unique");
    for table in ["missing", "missing", "twins"] {
        let error = result!(db.migrate(&[index_on(table)], tracking.clone()))
            .expect_err("the index cannot be built")
            .to_string();
        assert!(!error.contains("interrupted mid-apply"), "{error}");
    }
    let error = result!(db.migrate(&[index_on("twins")], tracking))
        .expect_err("the index is still there")
        .to_string();
    assert!(error.contains("interrupted mid-apply"), "{error}");
}

/// The index of a partitioned table is not valid before each partition has
/// one.
#[drizzle::test]
fn a_repair_accepts_the_index_of_a_partitioned_table(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    db.execute(SQL::raw(
        "CREATE TABLE whole (id INTEGER) PARTITION BY RANGE (id)",
    ));
    db.execute(SQL::raw("CREATE TABLE part PARTITION OF whole DEFAULT"));
    let migration = Migration::new(
        "20260801000006_partitioned",
        "CREATE INDEX whole_id ON ONLY whole (id);\n\
         --> statement-breakpoint\n\
         CREATE INDEX CONCURRENTLY part_id ON part (id);",
    );
    for statement in interrupted(&migration, tracking.clone(), 1) {
        db.execute(SQL::raw(statement));
    }
    let outcome = result!(db.migrate_with_repair(&[migration], tracking))?;
    assert_eq!(outcome.applied_tags().len(), 1);
    let indexes: Vec<String> = db.all(indexes_named("part_id"));
    assert_eq!(indexes.len(), 1);
}

/// Whether an `ALTER` ran cannot be seen for sure, so repair does not guess.
#[drizzle::test]
fn a_repair_refuses_statements_that_it_cannot_check(db: &mut TestDb<Empty>) {
    let tracking = Tracking::POSTGRES.schema(db.database.name.clone());
    db.execute(SQL::raw(
        "CREATE TABLE refuse_items (id INTEGER PRIMARY KEY)",
    ));
    let migration = Migration::new(
        "20260801000002_unprovable",
        "ALTER TABLE refuse_items ADD COLUMN note TEXT;\n\
         --> statement-breakpoint\n\
         CREATE INDEX CONCURRENTLY refuse_items_note_idx ON refuse_items (note);",
    );
    for statement in interrupted(&migration, tracking.clone(), 0) {
        db.execute(SQL::raw(statement));
    }

    let error = result!(db.migrate_with_repair(&[migration], tracking))
        .expect_err("the statement may have run")
        .to_string();
    for part in ["cannot repair", "statement 1", "UPDATE"] {
        assert!(error.contains(part), "{error}");
    }
    let indexes: Vec<String> = db.all(indexes_named("refuse_items_note_idx"));
    assert!(indexes.is_empty(), "nothing may be applied");
}
