use drizzle::core::SQL;
use drizzle::sqlite::prelude::*;
use drizzle_migrations::{Migration, Migrations, RenameHints, Schema as _, Snapshot, Tracking};

/// For the tests that start with an empty database.
#[derive(SQLiteSchema)]
struct Empty {}

/// The number of tables with this name.
fn tables_named(name: &str) -> SQL<'static, SQLiteValue<'static>> {
    SQL::raw(format!(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '{name}'"
    ))
}

fn columns_of(table: &str) -> SQL<'static, SQLiteValue<'static>> {
    SQL::raw(format!(
        "SELECT name FROM pragma_table_info('{table}') ORDER BY cid"
    ))
}

// =============================================================================
// Rebuilds
// =============================================================================

/// As `drizzle generate` writes it.
fn rebuild_migration() -> Migration {
    Migration::new(
        "20260824000000_strict_parent_rebuild",
        "PRAGMA foreign_keys=OFF;
         --> statement-breakpoint
         CREATE TABLE rebuild_parent_new (id INTEGER PRIMARY KEY) STRICT;
         --> statement-breakpoint
         INSERT INTO rebuild_parent_new SELECT * FROM rebuild_parent;
         --> statement-breakpoint
         DROP TABLE rebuild_parent;
         --> statement-breakpoint
         ALTER TABLE rebuild_parent_new RENAME TO rebuild_parent;
         --> statement-breakpoint
         PRAGMA foreign_keys=ON;",
    )
}

#[drizzle::test]
fn a_rebuild_keeps_cascade_children_and_restores_foreign_keys(db: &mut TestDb<Empty>) {
    for statement in [
        "CREATE TABLE rebuild_parent (id INTEGER PRIMARY KEY)",
        "CREATE TABLE rebuild_child (id INTEGER PRIMARY KEY, \
             parent_id INTEGER NOT NULL REFERENCES rebuild_parent(id) ON DELETE CASCADE)",
        "INSERT INTO rebuild_parent VALUES (1)",
        "INSERT INTO rebuild_child VALUES (1, 1)",
    ] {
        db.execute(SQL::raw(statement));
    }
    let migration = rebuild_migration();
    result!(db.migrate(std::slice::from_ref(&migration), Tracking::SQLITE))?;

    let children: Option<i64> = db.get(SQL::raw("SELECT count(*) FROM rebuild_child"));
    assert_eq!(children, Some(1), "DROP TABLE must not cascade");
    let foreign_keys: Option<i64> = db.get(SQL::raw("PRAGMA foreign_keys"));
    assert_eq!(foreign_keys, Some(1));
    let violations: Vec<String> = db.all(SQL::raw("PRAGMA foreign_key_check"));
    assert!(violations.is_empty());
    let sql: Option<String> = db.get(SQL::raw(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'rebuild_parent'",
    ));
    assert!(
        sql.as_ref().is_some_and(|sql| sql.ends_with("STRICT")),
        "{sql:?}"
    );
    let applied: Vec<String> = db.all(SQL::raw("SELECT name FROM __drizzle_migrations"));
    assert_eq!(applied, [migration.tag()]);
}

/// One trigger is on the table of the rebuild, and one on another table writes
/// to it.
#[drizzle::test]
fn a_rebuild_keeps_triggers(db: &mut TestDb<Empty>) {
    for statement in [
        "CREATE TABLE rebuild_parent (id INTEGER PRIMARY KEY)",
        "CREATE TABLE rebuild_source (id INTEGER PRIMARY KEY)",
        "CREATE TABLE rebuild_log (id INTEGER)",
        "INSERT INTO rebuild_parent VALUES (1)",
        "CREATE TRIGGER log_parent AFTER INSERT ON rebuild_parent BEGIN INSERT INTO rebuild_log VALUES (new.id); END",
        "CREATE TRIGGER copy_source AFTER INSERT ON rebuild_source BEGIN INSERT INTO rebuild_parent VALUES (new.id); END",
    ] {
        db.execute(SQL::raw(statement));
    }
    result!(db.migrate(&[rebuild_migration()], Tracking::SQLITE))?;

    db.execute(SQL::raw("INSERT INTO rebuild_source VALUES (7)"));
    let logged: Vec<i64> = db.all(SQL::raw("SELECT id FROM rebuild_log"));
    assert_eq!(logged, [7]);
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
             (id INTEGER PRIMARY KEY AUTOINCREMENT, hash text NOT NULL, created_at numeric)"
            .to_owned(),
        format!(
            "INSERT INTO __drizzle_migrations (hash, created_at) VALUES ('{hash}', {created_at})"
        ),
    ]
}

#[drizzle::test]
fn applied_migrations_are_not_checked_again(db: &mut TestDb<Empty>) {
    let applied = Migration::new(
        "20260824000000_legacy_rebuild",
        "CREATE TABLE legacy_rebuild (id INTEGER PRIMARY KEY)",
    );
    result!(db.migrate(std::slice::from_ref(&applied), Tracking::SQLITE))?;

    // The PRAGMA without its counterpart would be refused in a new migration.
    let edited = Migration::new(
        applied.tag(),
        "PRAGMA foreign_keys=OFF;\n--> statement-breakpoint\nSELECT 1;",
    );
    let outcome = result!(db.migrate(&[edited], Tracking::SQLITE))?;
    assert!(outcome.is_up_to_date());
}

#[cfg(feature = "rusqlite")]
#[test]
fn rusqlite_runtime_migrate_serializes_concurrent_runners() {
    use std::sync::{Arc, Barrier};

    let file = crate::common::helpers::TempFile::new();
    let barrier = Arc::new(Barrier::new(2));
    let migration = Migration::new(
        "20260712000000_concurrent",
        "CREATE TABLE IF NOT EXISTS migration_effects(value INTEGER NOT NULL);
         INSERT INTO migration_effects(value) VALUES (1);",
    );

    let handles = (0..2)
        .map(|_| {
            let path = file.path().to_owned();
            let barrier = Arc::clone(&barrier);
            let migration = migration.clone();
            std::thread::spawn(move || {
                let connection = rusqlite::Connection::open(path).expect("open concurrent DB");
                let (database, ()) = drizzle::sqlite::rusqlite::Drizzle::<()>::new(connection);
                barrier.wait();
                database.migrate(&[migration], Tracking::SQLITE)
            })
        })
        .collect::<Vec<_>>();

    let outcomes = handles
        .into_iter()
        .map(|handle| handle.join().expect("migration thread").expect("migrate"))
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, drizzle_migrations::MigrateOutcome::Applied { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| outcome.is_up_to_date())
            .count(),
        1
    );

    let connection = rusqlite::Connection::open(file.path()).expect("reopen concurrent DB");
    let effect_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM migration_effects", [], |row| {
            row.get(0)
        })
        .expect("count migration effects");
    assert_eq!(effect_count, 1, "migration body must execute exactly once");
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn turso_up_to_date_migration_check_is_read_only() {
    let file = crate::common::helpers::TempFile::new();
    let database = turso::Builder::new_local(file.path())
        .experimental_mvcc_passive_checkpoint(true)
        .build()
        .await
        .expect("build Turso database");
    let migration_connection = database.connect().expect("migration connection");
    let mut writer_connection = database.connect().expect("writer connection");
    let (mut db, ()) = drizzle::sqlite::turso::Drizzle::<()>::new(migration_connection);
    let migration = Migration::new(
        "20260731000000_read_only_current_check",
        "CREATE TABLE records(value INTEGER NOT NULL)",
    );

    db.migrate(std::slice::from_ref(&migration), Tracking::SQLITE)
        .await
        .expect("apply migration");
    let writer = writer_connection
        .transaction_with_behavior(turso::transaction::TransactionBehavior::Immediate)
        .await
        .expect("begin concurrent writer");
    writer
        .execute("INSERT INTO records(value) VALUES (1)", ())
        .await
        .expect("hold an uncommitted write");

    let outcome = db
        .migrate(&[migration], Tracking::SQLITE)
        .await
        .expect("an up-to-date migration check must not request a write lock");
    assert!(outcome.is_up_to_date());
    writer.rollback().await.expect("rollback concurrent writer");
    writer_connection
        .execute("INSERT INTO records(value) VALUES (2)", ())
        .await
        .expect("the completed migration metadata cursor must release its read transaction");
}

/// The name identifies a migration, not when it was made.
#[drizzle::test]
fn migrations_made_in_the_same_second_both_run(db: &mut TestDb<Empty>) {
    result!(db.migrate(&[first_migration()], Tracking::SQLITE))?;
    let both = [first_migration(), second_migration()];
    result!(db.migrate(&both, Tracking::SQLITE))?;

    let applied: Vec<String> = db.all(SQL::raw(
        "SELECT name FROM __drizzle_migrations ORDER BY id",
    ));
    assert_eq!(applied, both.each_ref().map(Migration::tag));
    let made: Option<i64> = db.get(tables_named("runtime_b"));
    assert_eq!(made, Some(1));
}

#[drizzle::test]
fn a_legacy_tracking_table_is_upgraded(db: &mut TestDb<Empty>) {
    for statement in legacy_tracking_table("runtime_hash_a", 1_680_271_923_000) {
        db.execute(SQL::raw(statement));
    }
    result!(db.migrate(&[first_migration()], Tracking::SQLITE))?;

    let columns: Vec<String> = db.all(columns_of("__drizzle_migrations"));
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
    for statement in legacy_tracking_table("runtime_hash_b", 1_680_271_923_000) {
        db.execute(SQL::raw(statement));
    }
    let both = [first_migration(), second_migration()];
    result!(db.migrate(&both, Tracking::SQLITE))?;

    let applied: Vec<String> = db.all(SQL::raw(
        "SELECT name FROM __drizzle_migrations ORDER BY id",
    ));
    assert_eq!(applied, [both[1].tag(), both[0].tag()]);
}

#[drizzle::test]
fn a_legacy_row_without_a_migration_is_an_error(db: &mut TestDb<Empty>) {
    for statement in legacy_tracking_table("unknown_hash", 1_680_271_924_000) {
        db.execute(SQL::raw(statement));
    }
    let error = result!(db.migrate(&[first_migration()], Tracking::SQLITE))
        .expect_err("no migration has the row's hash");
    assert!(
        error.to_string().contains("do not match local migrations"),
        "{error}"
    );
    let columns: Vec<String> = db.all(columns_of("__drizzle_migrations"));
    assert_eq!(columns, ["id", "hash", "created_at"]);
}

/// drizzle-orm's upgrade of the table (`up-migrations/sqlite.ts`) writes
/// `applied_at = NULL`. Those rows are applied, not interrupted.
#[drizzle::test]
fn rows_upgraded_by_drizzle_orm_are_applied(db: &mut TestDb<Empty>) {
    let [first, second] = [first_migration(), second_migration()];
    let [table, row] = legacy_tracking_table(first.hash(), 1_704_067_200_000);
    for statement in [
        table,
        row,
        "ALTER TABLE __drizzle_migrations ADD COLUMN name text".to_owned(),
        "ALTER TABLE __drizzle_migrations ADD COLUMN applied_at TEXT".to_owned(),
        format!(
            "UPDATE __drizzle_migrations SET name = '{}', applied_at = NULL",
            first.tag()
        ),
    ] {
        db.execute(SQL::raw(statement));
    }
    let outcome = result!(db.migrate(&[first, second.clone()], Tracking::SQLITE))?;
    assert_eq!(outcome.applied_tags(), [second.tag()]);
}

// =============================================================================
// Interrupted migrations
// =============================================================================
//
// A process that is killed after some statements of a migration leaves a row
// without `applied_at`. `migrate` refuses to go on from there, instead of
// failing on a table that exists, and `migrate_with_repair` runs the rest.

fn two_statements() -> Migration {
    Migration::new(
        "20260801000000_partial",
        "CREATE TABLE partial_first (id INTEGER PRIMARY KEY);\n\
         --> statement-breakpoint\n\
         CREATE TABLE partial_second (id INTEGER PRIMARY KEY);",
    )
}

/// What a killed process leaves: the row that the migration started, and the
/// effect of its first `count` statements.
fn interrupted(migration: &Migration, count: usize) -> Vec<String> {
    let set = Migrations::with_tracking(
        vec![migration.clone()],
        drizzle_types::Dialect::SQLite,
        Tracking::SQLITE,
    );
    let mut statements = vec![
        set.create_table_sql(),
        set.record_migration_started_sql(migration),
    ];
    statements.extend_from_slice(&migration.statements()[..count]);
    statements
}

#[drizzle::test]
fn an_interrupted_migration_is_repaired(db: &mut TestDb<Empty>) {
    let migration = two_statements();
    for statement in interrupted(&migration, 1) {
        db.execute(SQL::raw(statement));
    }

    let error = result!(db.migrate(std::slice::from_ref(&migration), Tracking::SQLITE))
        .expect_err("the migration was interrupted")
        .to_string();
    for part in [migration.tag(), "interrupted mid-apply", "--repair"] {
        assert!(error.contains(part), "{error}");
    }
    assert!(
        !error.contains("partial_first already exists"),
        "the first statement must not run again: {error}"
    );

    let outcome =
        result!(db.migrate_with_repair(std::slice::from_ref(&migration), Tracking::SQLITE))?;
    assert_eq!(outcome.applied_tags(), [migration.tag()]);
    let second: Option<i64> = db.get(tables_named("partial_second"));
    assert_eq!(second, Some(1));

    let outcome = result!(db.migrate(&[migration], Tracking::SQLITE))?;
    assert!(outcome.is_up_to_date(), "{outcome:?}");
}

/// Whether an `ALTER` ran cannot be seen for sure, so repair does not guess.
#[drizzle::test]
fn a_repair_refuses_statements_that_it_cannot_check(db: &mut TestDb<Empty>) {
    let migration = Migration::new(
        "20260801000001_unprovable",
        "ALTER TABLE partial_first ADD COLUMN note TEXT;\n\
         --> statement-breakpoint\n\
         CREATE TABLE partial_third (id INTEGER PRIMARY KEY);",
    );
    db.execute(SQL::raw(
        "CREATE TABLE partial_first (id INTEGER PRIMARY KEY)",
    ));
    for statement in interrupted(&migration, 0) {
        db.execute(SQL::raw(statement));
    }

    let error = result!(db.migrate_with_repair(&[migration], Tracking::SQLITE))
        .expect_err("the statement may have run")
        .to_string();
    for part in ["cannot repair", "statement 1", "UPDATE"] {
        assert!(error.contains(part), "{error}");
    }
    let third: Option<i64> = db.get(tables_named("partial_third"));
    assert_eq!(third, Some(0), "nothing may be applied");
}

#[drizzle::test]
fn a_finished_migration_is_recorded_as_applied(db: &mut TestDb<Empty>) {
    let migration = two_statements();
    let outcome = result!(db.migrate(std::slice::from_ref(&migration), Tracking::SQLITE))?;
    assert_eq!(outcome.applied_tags(), [migration.tag()]);
    let unfinished: Option<i64> = db.get(SQL::raw(
        "SELECT count(*) FROM __drizzle_migrations WHERE applied_at IS NULL",
    ));
    assert_eq!(unfinished, Some(0));

    let outcome = result!(db.migrate(&[migration], Tracking::SQLITE))?;
    assert!(outcome.is_up_to_date());
}

// =============================================================================
// Push
// =============================================================================

#[SQLiteTable(NAME = "push_users")]
struct PushUser {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    email: Option<String>,
}

#[derive(SQLiteSchema)]
struct PushSchema {
    push_user: PushUser,
}

#[drizzle::test]
fn push_makes_the_tables(db: &mut TestDb<Empty>) {
    let schema = PushSchema::default();
    result!(db.push(&schema))?;

    let PushSchema { push_user } = schema;
    db.insert(push_user)
        .values([InsertPushUser::new("Alice").with_id(1)])
        .execute();
    result!(db.push(&schema))?;
    let names: Vec<String> = db.select(push_user.name).from(push_user).all();
    assert_eq!(names, ["Alice"], "the second push changes nothing");
}

/// Where the trigger of a test writes.
#[SQLiteTable(NAME = "push_log")]
struct PushLog {
    value: Option<String>,
}

#[derive(SQLiteSchema)]
struct PushTriggerSchema {
    push_user: PushUser,
    push_log: PushLog,
}

/// The older table has a nullable `name`, which only a rebuild changes, and a
/// `nickname`.
fn older_push_tables(trigger: &str) -> [&str; 6] {
    [
        "DROP TABLE IF EXISTS push_users",
        "DROP TABLE IF EXISTS push_log",
        "CREATE TABLE push_users (id INTEGER PRIMARY KEY, name TEXT, email TEXT, nickname TEXT)",
        "CREATE TABLE push_log (value TEXT)",
        "INSERT INTO push_users VALUES (1, 'a', NULL, NULL)",
        trigger,
    ]
}

#[drizzle::test]
fn a_rebuild_by_push_keeps_triggers(db: &mut TestDb<Empty>) {
    let schema = PushTriggerSchema::default();
    let trigger = "CREATE TRIGGER log_name AFTER UPDATE ON push_users BEGIN INSERT INTO push_log VALUES (new.name); END";
    for statement in older_push_tables(trigger) {
        db.execute(SQL::raw(statement));
    }
    result!(db.push(&schema))?;
    db.execute(SQL::raw("UPDATE push_users SET name = 'b'"));
    let logged: Vec<String> = db.all(SQL::raw("SELECT value FROM push_log"));
    assert_eq!(logged, ["b"]);

    // The trigger reads a column that the rebuild removes. Pushing it would
    // make every later update fail. Turso does not check triggers when a table
    // is renamed, so there the push cannot tell.
    if DRIVER == "turso" {
        return Ok(());
    }
    let trigger = trigger.replace("new.name", "new.nickname");
    for statement in older_push_tables(&trigger) {
        db.execute(SQL::raw(statement.to_owned()));
    }
    let error = result!(db.push(&schema))
        .expect_err("the trigger no longer fits")
        .to_string();
    for part in ["log_name", "new.nickname"] {
        assert!(error.contains(part), "{error}");
    }
    db.execute(SQL::raw("UPDATE push_users SET nickname = 'c'"));
    let logged: Vec<String> = db.all(SQL::raw("SELECT value FROM push_log"));
    assert_eq!(logged, ["c"], "nothing was changed");
}

#[SQLiteTable(NAME = "push_parents")]
struct PushParent {
    #[column(PRIMARY)]
    id: i64,
}

#[SQLiteTable(
    NAME = "push_children",
    UNIQUE(a, b),
    UNIQUE(b, c, name = "push_children_named_uq"),
    CHECK(expr = "a < b")
)]
struct PushChild {
    #[column(PRIMARY)]
    id: i64,
    a: i64,
    b: i64,
    c: i64,
    #[column(check = "age >= 0")]
    age: i64,
    #[column(collate = "NOCASE")]
    name: String,
    #[column(generated(virtual, "a * 2"))]
    doubled: i64,
    #[column(references = PushParent::id, on_delete = cascade)]
    parent: i64,
}

#[SQLiteIndex(unique, where = "age > 3")]
struct PushChildIdx(
    #[index(collate = RTRIM, desc)] PushChild::name,
    #[index(desc)] PushChild::age,
    #[index(expr = "a + b", desc)] PushChild::a,
    PushChild::c,
);

#[derive(SQLiteSchema)]
struct PushConstraintSchema {
    parent: PushParent,
    child: PushChild,
    child_idx: PushChildIdx,
}

/// Introspection reads back CHECK constraints, collations, generated
/// columns, constraint names and index columns, so a second push has nothing
/// to do.
#[drizzle::test]
fn push_converges_on_constraints_collations_and_generated_columns(db: &mut TestDb<Empty>) {
    let schema = PushConstraintSchema::default();
    result!(db.push(&schema))?;
    let live = result!(db.introspect())?;
    assert_no_changes(&live, &schema.to_snapshot());
}

#[SQLiteTable(NAME = "push_stored")]
struct PushStored {
    #[column(PRIMARY)]
    id: i64,
    #[column(generated(stored, "id * 2"))]
    doubled: i64,
}

#[derive(SQLiteSchema)]
struct PushStoredSchema {
    stored: PushStored,
}

/// Turso has only virtual generated columns.
#[drizzle::test]
fn push_converges_on_a_stored_generated_column(db: &mut TestDb<Empty>) {
    if DRIVER == "turso" {
        return Ok(());
    }
    let schema = PushStoredSchema::default();
    result!(db.push(&schema))?;
    let live = result!(db.introspect())?;
    assert_no_changes(&live, &schema.to_snapshot());
}

/// The generated value takes the place of the stored one.
#[drizzle::test]
fn push_does_not_generate_over_values(db: &mut TestDb<Empty>) {
    if DRIVER == "turso" {
        return Ok(());
    }
    for statement in [
        "CREATE TABLE push_stored (id integer PRIMARY KEY NOT NULL, doubled integer)",
        "INSERT INTO push_stored VALUES (1, 42)",
    ] {
        db.execute(SQL::raw(statement));
    }
    let schema = PushStoredSchema::default();
    let error = result!(db.push(&schema)).expect_err("a value goes");
    assert!(
        error
            .to_string()
            .contains("column `push_stored.doubled` holds 1 row(s)"),
        "{error}"
    );
    db.execute(SQL::raw("UPDATE push_stored SET doubled = NULL"));
    result!(db.push(&schema))?;
    let doubled: Vec<i64> = db.select(schema.stored.doubled).from(schema.stored).all();
    assert_eq!(doubled, [2]);
}

fn assert_no_changes(live: &Snapshot, schema: &Snapshot) {
    let plan = drizzle_migrations::diff(live, schema).expect("diff");
    assert!(plan.statements.is_empty(), "{:#?}", plan.statements);
}

#[SQLiteTable(NAME = "implicit_parents")]
struct ImplicitParent {
    #[column(PRIMARY)]
    id: i64,
}

#[SQLiteTable(NAME = "implicit_children")]
struct ImplicitChild {
    #[column(PRIMARY)]
    id: i64,
    #[column(references = ImplicitParent::id)]
    parent: i64,
}

#[derive(SQLiteSchema)]
struct ImplicitReferenceSchema {
    parent: ImplicitParent,
    child: ImplicitChild,
}

/// `REFERENCES parent` without a column is to the parent's primary key, for
/// which SQLite reports no column.
#[drizzle::test]
fn introspection_resolves_a_reference_to_the_primary_key(db: &mut TestDb<Empty>) {
    let schema = ImplicitReferenceSchema::default();
    result!(db.push(&schema))?;

    db.execute(SQL::raw("DROP TABLE implicit_children"));
    db.execute(SQL::raw(
        "CREATE TABLE implicit_children (\
             id INTEGER PRIMARY KEY, \
             parent INTEGER NOT NULL, \
             CONSTRAINT fk_implicit_children_parent_implicit_parents_id_fk \
                 FOREIGN KEY (parent) REFERENCES implicit_parents\
         )",
    ));

    let live = result!(db.introspect())?;
    assert_no_changes(&live, &schema.to_snapshot());
}

/// A column that went away while another appeared may be a rename: push
/// asks instead of guessing, and keeps the rows once told.
#[drizzle::test]
fn push_asks_before_it_renames(db: &mut TestDb<Empty>) {
    let schema = PushSchema::default();
    db.execute(SQL::raw(
        "CREATE TABLE `push_users` (`id` integer PRIMARY KEY NOT NULL, `display` text NOT NULL, `email` text)",
    ));
    db.execute(SQL::raw(
        "INSERT INTO `push_users` VALUES (1, 'Alice', NULL)",
    ));

    let error = result!(db.push(&schema))
        .expect_err("it may be a rename")
        .to_string();
    assert!(
        error.contains(r#".rename_column("push_users", "display", "name")"#),
        "{error}"
    );

    let hints = RenameHints::new().rename_column("push_users", "display", "name");
    result!(db.push_with(&schema, &hints))?;
    let names: Vec<String> = db.all(SQL::raw("SELECT name FROM push_users"));
    assert_eq!(names, ["Alice"]);
}

/// Push drops a table that the schema does not have only while it is empty.
#[drizzle::test]
fn push_does_not_drop_rows(db: &mut TestDb<Empty>) {
    let schema = PushSchema::default();
    result!(db.push(&schema))?;
    db.execute(SQL::raw(
        "CREATE TABLE `scratch` (`id` integer PRIMARY KEY)",
    ));
    result!(db.push(&schema))?;
    let scratch: Option<i64> = db.get(tables_named("scratch"));
    assert_eq!(scratch, Some(0));

    db.execute(SQL::raw("CREATE TABLE `audit` (`id` integer PRIMARY KEY)"));
    db.execute(SQL::raw("INSERT INTO `audit` VALUES (1), (2)"));
    let error = result!(db.push(&schema)).expect_err("the table has rows");
    assert!(
        error.to_string().contains("table `audit` holds 2 row(s)"),
        "{error}"
    );
    let audit: Option<i64> = db.get(SQL::raw("SELECT count(*) FROM audit"));
    assert_eq!(audit, Some(2));
}

#[SQLiteTable(NAME = "named_key_owners")]
struct NamedKeyOwner {
    #[column(PRIMARY)]
    id: i64,
}

#[SQLiteTable(
    NAME = "named_key_parents",
    PRIMARY_KEY(name = "named_key_parents_key")
)]
struct NamedKeyParent {
    #[column(PRIMARY)]
    tenant: i64,
    #[column(PRIMARY)]
    id: i64,
}

#[SQLiteTable(
    NAME = "named_key_children",
    PRIMARY_KEY(name = "named_key_children_key"),
    FOREIGN_KEY(
        columns(tenant, parent),
        references(NamedKeyParent, tenant, id),
        name = "named_key_children_parent_fk"
    )
)]
struct NamedKeyChild {
    #[column(PRIMARY)]
    id: i64,
    tenant: i64,
    parent: i64,
    #[column(references = NamedKeyOwner::id, fk_name = "named_key_children_owner_fk")]
    owner: i64,
}

#[derive(SQLiteSchema)]
struct NamedKeySchema {
    owner: NamedKeyOwner,
    parent: NamedKeyParent,
    child: NamedKeyChild,
}

#[test]
fn constraint_names_reach_the_ddl_sql() {
    assert_eq!(
        NamedKeyChild::ddl_sql(),
        "CREATE TABLE `named_key_children` (\n\t`id` INTEGER NOT NULL,\n\t`tenant` INTEGER NOT NULL,\n\t`parent` INTEGER NOT NULL,\n\t`owner` INTEGER NOT NULL,\n\tCONSTRAINT `named_key_children_key` PRIMARY KEY(`id`),\n\tCONSTRAINT `named_key_children_owner_fk` FOREIGN KEY (`owner`) REFERENCES `named_key_owners`(`id`),\n\tCONSTRAINT `named_key_children_parent_fk` FOREIGN KEY (`tenant`, `parent`) REFERENCES `named_key_parents`(`tenant`, `id`)\n);"
    );
}

/// Named primary and foreign keys survive push, introspection and `pull`, and
/// a named `INTEGER` key still fills itself as the rowid.
#[drizzle::test]
fn constraint_names_survive_introspection(db: &mut TestDb<Empty>) {
    use drizzle::migrations::sqlite::{SQLiteDDL, SQLiteEntity};
    use drizzle_migrations::sqlite::codegen::{CodegenOptions, generate_rust_schema};

    let schema = NamedKeySchema::default();
    result!(db.push(&schema))?;
    let live = result!(db.introspect())?;
    assert_no_changes(&live, &schema.to_snapshot());

    let Snapshot::SQLite(live) = live else {
        panic!("expected a SQLite snapshot");
    };
    let explicit: Vec<&str> = live
        .ddl
        .iter()
        .filter_map(|entity| match entity {
            SQLiteEntity::PrimaryKey(key) if key.name_explicit => Some(key.name.as_ref()),
            SQLiteEntity::ForeignKey(key) if key.name_explicit => Some(key.name.as_ref()),
            _ => None,
        })
        .collect();
    for name in [
        "named_key_parents_key",
        "named_key_children_key",
        "named_key_children_owner_fk",
        "named_key_children_parent_fk",
    ] {
        assert!(explicit.contains(&name), "{name} missing from {explicit:?}");
    }

    let ddl = SQLiteDDL::from_entities(live.ddl);
    let code = generate_rust_schema(&ddl, &CodegenOptions::default()).code;
    for attribute in [
        r#"primary_key(name = "named_key_children_key")"#,
        r#"fk_name = "named_key_children_owner_fk""#,
        r#"name = "named_key_children_parent_fk""#,
    ] {
        assert!(
            code.contains(attribute),
            "{attribute} missing from:\n{code}"
        );
    }

    let NamedKeySchema {
        owner,
        parent,
        child,
    } = schema;
    db.insert(owner)
        .values([InsertNamedKeyOwner::new().with_id(1)])
        .execute();
    db.insert(parent)
        .values([InsertNamedKeyParent::new(1, 1)])
        .execute();
    db.insert(child)
        .values([InsertNamedKeyChild::new(1, 1, 1)])
        .execute();
    let rows: Vec<SelectNamedKeyChild> = db.select(()).from(child).all();
    assert_eq!(rows[0].id, 1);
}
