#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::core::expr::*;
use drizzle::migrations::Schema as MigrationSchema;
use drizzle::sqlite::prelude::*;

#[SQLiteTable(NAME = "strict_table", STRICT)]
struct StrictTable {
    #[column(PRIMARY)]
    id: i32,
    #[column(COLLATE = NOCASE)]
    content: String,
}

#[SQLiteTable(NAME = "strict_without_rowid", STRICT, WITHOUT_ROWID)]
struct StrictWithoutRowid {
    #[column(PRIMARY)]
    key: String,
    content: Option<String>,
}

#[SQLiteTable(
    NAME = "macro_ddl",
    UNIQUE(columns(name, score)),
    UNIQUE(name = "macro_ddl_created_name_uq", columns(created_at, name))
)]
struct SQLiteMacroDdl {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    #[column(CHECK = "score >= 0")]
    score: i32,
    #[column(default = CURRENT_TIMESTAMP)]
    created_at: String,
    #[column(default = "guest")]
    role: String,
    #[column(default = strftime("%s", "now"))]
    created_at_unix: i64,
    #[column(generated(stored, "length(name)"))]
    name_len_stored: i32,
    #[column(generated(virtual, "length(name)"))]
    name_len_virtual: i32,
}

#[derive(SQLiteSchema)]
struct SQLiteMacroDdlSchema {
    table: SQLiteMacroDdl,
}

#[SQLiteTable(NAME = "macro_generated_rebuild")]
struct SQLiteGeneratedRebuildBase {
    #[column(PRIMARY)]
    id: i32,
    name: String,
}

#[SQLiteTable(NAME = "macro_generated_rebuild")]
struct SQLiteGeneratedRebuildStored {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    #[column(generated(stored, "length(name)"))]
    name_len: i32,
}

#[derive(SQLiteSchema)]
struct SQLiteGeneratedRebuildBaseSchema {
    table: SQLiteGeneratedRebuildBase,
}

#[derive(SQLiteSchema)]
struct SQLiteGeneratedRebuildStoredSchema {
    table: SQLiteGeneratedRebuildStored,
}

#[test]
fn table_options_and_collations_reach_the_ddl() {
    let sql = "CREATE TABLE `strict_table` (\n\t`id` INTEGER PRIMARY KEY,\n\t`content` TEXT NOT NULL COLLATE NOCASE\n) STRICT;";
    assert_eq!(StrictTable::ddl_sql(), sql);
    assert_eq!(
        <StrictTable as drizzle::core::SQLSchema<
            '_,
            drizzle::sqlite::common::SQLiteSchemaType,
            drizzle::sqlite::values::SQLiteValue<'_>,
        >>::SQL,
        sql
    );
    assert_eq!(
        StrictWithoutRowid::ddl_sql(),
        "CREATE TABLE `strict_without_rowid` (\n\t`key` TEXT PRIMARY KEY NOT NULL,\n\t`content` TEXT\n) WITHOUT ROWID, STRICT;"
    );

    let sql = collate(StrictTable::new().content, "NOCASE").to_sql().sql();
    assert_eq!(sql, r#"("strict_table"."content" COLLATE "NOCASE")"#);
}

#[test]
fn sqlite_macro_ddl_features() {
    let expected = "CREATE TABLE `macro_ddl` (\n\t`id` INTEGER PRIMARY KEY,\n\t`name` TEXT NOT NULL,\n\t`score` INTEGER NOT NULL,\n\t`created_at` TEXT DEFAULT CURRENT_TIMESTAMP NOT NULL,\n\t`role` TEXT DEFAULT 'guest' NOT NULL,\n\t`created_at_unix` INTEGER DEFAULT (strftime('%s', 'now')) NOT NULL,\n\t`name_len_stored` INTEGER GENERATED ALWAYS AS (length(name)) STORED NOT NULL,\n\t`name_len_virtual` INTEGER GENERATED ALWAYS AS (length(name)) VIRTUAL NOT NULL,\n\tCONSTRAINT `macro_ddl_name_score_unique` UNIQUE(`name`, `score`),\n\tCONSTRAINT `macro_ddl_created_name_uq` UNIQUE(`created_at`, `name`),\n\tCONSTRAINT `macro_ddl_score_check` CHECK(score >= 0)\n);";
    assert_eq!(SQLiteMacroDdl::ddl_sql(), expected);

    let const_sql = <SQLiteMacroDdl as drizzle::core::SQLSchema<
        '_,
        drizzle::sqlite::common::SQLiteSchemaType,
        drizzle::sqlite::values::SQLiteValue<'_>,
    >>::SQL;
    assert_eq!(const_sql, expected);
}

#[cfg(feature = "rusqlite")]
#[test]
fn rusqlite_executes_sqlite_macro_ddl_features() {
    let conn = rusqlite::Connection::open_in_memory().expect("open in-memory sqlite");
    conn.execute(SQLiteMacroDdl::ddl_sql(), [])
        .expect("create sqlite macro ddl table");

    conn.execute(
        "INSERT INTO macro_ddl (name, score) VALUES (?1, ?2)",
        ("alice", 7),
    )
    .expect("insert valid row");

    let (stored, virtual_col, created_at_present): (i32, i32, i32) = conn
        .query_row(
            "SELECT name_len_stored, name_len_virtual, created_at IS NOT NULL FROM macro_ddl WHERE name = 'alice'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("query generated columns");
    assert_eq!(stored, 5);
    assert_eq!(virtual_col, 5);
    assert_eq!(created_at_present, 1);

    let check_result = conn.execute(
        "INSERT INTO macro_ddl (name, score) VALUES (?1, ?2)",
        ("bad", -1),
    );
    assert!(
        check_result.is_err(),
        "expected CHECK constraint violation for negative score"
    );
}

#[test]
fn sqlite_macro_snapshot_carries_column_ddl_metadata() {
    let snapshot = SQLiteMacroDdlSchema::new().to_snapshot();
    let drizzle::migrations::Snapshot::Sqlite(snapshot) = snapshot else {
        panic!("expected sqlite snapshot");
    };

    let columns = snapshot
        .ddl
        .iter()
        .filter_map(|entity| match entity {
            drizzle::migrations::sqlite::SqliteEntity::Column(column) => Some(column),
            _ => None,
        })
        .collect::<Vec<_>>();

    let created_at = columns
        .iter()
        .find(|column| column.name == "created_at")
        .expect("created_at column");
    assert_eq!(created_at.default.as_deref(), Some("CURRENT_TIMESTAMP"));

    let stored = columns
        .iter()
        .find(|column| column.name == "name_len_stored")
        .expect("stored generated column");
    let stored_generated = stored
        .generated
        .as_ref()
        .expect("stored generated metadata");
    assert_eq!(stored_generated.expression, "(length(name))");
    assert_eq!(
        stored_generated.gen_type,
        drizzle::migrations::sqlite::GeneratedType::Stored
    );

    let virtual_col = columns
        .iter()
        .find(|column| column.name == "name_len_virtual")
        .expect("virtual generated column");
    let virtual_generated = virtual_col
        .generated
        .as_ref()
        .expect("virtual generated metadata");
    assert_eq!(virtual_generated.expression, "(length(name))");
    assert_eq!(
        virtual_generated.gen_type,
        drizzle::migrations::sqlite::GeneratedType::Virtual
    );

    assert!(
        snapshot.ddl.iter().any(|entity| matches!(
            entity,
            drizzle::migrations::sqlite::SqliteEntity::CheckConstraint(check)
                if check.name == "macro_ddl_score_check" && check.value == "score >= 0"
        )),
        "check constraint metadata missing"
    );

    assert!(
        snapshot.ddl.iter().any(|entity| matches!(
            entity,
            drizzle::migrations::sqlite::SqliteEntity::UniqueConstraint(unique)
                if unique.name == "macro_ddl_name_score_unique"
                    && unique.columns.iter().map(|col| col.as_ref()).collect::<Vec<_>>() == ["name", "score"]
                    && !unique.name_explicit
        )),
        "default-named composite unique metadata missing"
    );
    assert!(
        snapshot.ddl.iter().any(|entity| matches!(
            entity,
            drizzle::migrations::sqlite::SqliteEntity::UniqueConstraint(unique)
                if unique.name == "macro_ddl_created_name_uq"
                    && unique.name_explicit
        )),
        "explicitly named composite unique metadata missing"
    );
}

#[test]
fn sqlite_macro_stored_generated_column_diff_rebuilds_table() {
    let drizzle::migrations::Snapshot::Sqlite(prev) =
        SQLiteGeneratedRebuildBaseSchema::new().to_snapshot()
    else {
        panic!("expected sqlite snapshot");
    };
    let drizzle::migrations::Snapshot::Sqlite(cur) =
        SQLiteGeneratedRebuildStoredSchema::new().to_snapshot()
    else {
        panic!("expected sqlite snapshot");
    };

    let prev = drizzle::migrations::sqlite::SQLiteDDL::from_entities(prev.ddl);
    let cur = drizzle::migrations::sqlite::SQLiteDDL::from_entities(cur.ddl);
    let migration = drizzle::migrations::sqlite::compute_migration(&prev, &cur);

    assert_eq!(
        migration.sql_statements.len(),
        6,
        "expected table rebuild for stored generated column, got: {:?}",
        migration.sql_statements
    );
    assert!(
        migration.sql_statements[1].contains("CREATE TABLE `__new_macro_generated_rebuild`")
            && migration.sql_statements[1]
                .contains("`name_len` INTEGER GENERATED ALWAYS AS (length(name)) STORED NOT NULL"),
        "expected rebuild CREATE TABLE with stored generated column, got: {}",
        migration.sql_statements[1]
    );
}

#[cfg(feature = "rusqlite")]
#[test]
fn rusqlite_executes_strict_without_rowid() {
    let conn = rusqlite::Connection::open_in_memory().expect("open in-memory sqlite");
    conn.execute(StrictWithoutRowid::ddl_sql(), [])
        .expect("execute strict without rowid create table");
}

#[SQLiteTable(NAME = "departments")]
struct Department {
    #[column(PRIMARY)]
    id: i32,
    name: String,
}

#[SQLiteTable(NAME = "employees")]
struct Employee {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    #[column(REFERENCES = Department::id)]
    department_id: i32,
    #[column(REFERENCES = Employee::id)]
    manager_id: Option<i32>,
}

#[SQLiteTable(NAME = "projects")]
struct Project {
    #[column(PRIMARY)]
    id: i32,
    title: String,
    #[column(REFERENCES = Employee::id)]
    lead_id: i32,
}

#[SQLiteIndex(unique)]
struct ProjectTitleIdx(Project::title);

#[SQLiteIndex]
struct EmployeeDeptIdx(Employee::department_id);

#[SQLiteIndex]
struct EmployeeManagerIdx(Employee::manager_id);

// Each index and table is declared before what it needs.
#[derive(SQLiteSchema)]
struct ComplexTestSchema {
    project_title_idx: ProjectTitleIdx,
    project: Project,
    employee_manager_idx: EmployeeManagerIdx,
    employee: Employee,
    employee_dept_idx: EmployeeDeptIdx,
    department: Department,
}

#[drizzle::test]
fn schemas_give_their_items_and_create_them_in_a_working_order(db: &mut TestDb<ComplexTestSchema>) {
    let statements: Vec<_> = schema.create_statements().expect("create statements");
    assert_eq!(statements.len(), 6, "{statements:?}");
    let position = |needle: &str| {
        statements
            .iter()
            .position(|sql| sql.contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing: {statements:?}"))
    };
    for (table, index) in [
        (
            "CREATE TABLE `projects`",
            r#"CREATE UNIQUE INDEX `project_title_idx`"#,
        ),
        (
            "CREATE TABLE `employees`",
            r#"CREATE INDEX `employee_dept_idx`"#,
        ),
        (
            "CREATE TABLE `employees`",
            r#"CREATE INDEX `employee_manager_idx`"#,
        ),
    ] {
        assert!(position(table) < position(index), "{statements:?}");
    }
    assert!(position("CREATE TABLE `departments`") < statements.len());
    // SQLite does not check a reference when it creates a table, so the order
    // of the tables only has to be stable.
    let again: Vec<_> = schema.create_statements().expect("create statements");
    assert_eq!(statements, again);

    // `items()` and `into()` keep the declared order.
    let (title_idx, project, _, employee, dept_idx, department) = schema.items();
    assert_eq!(title_idx.name(), "project_title_idx");
    assert!(title_idx.is_unique() && !dept_idx.is_unique());
    assert_eq!(
        [project.name(), employee.name(), department.name()],
        ["projects", "employees", "departments"]
    );
    let (_, _, _, _, _, department) = schema.into();
    let changed = db
        .insert(department)
        .values([InsertDepartment::new("Research")])
        .execute();
    assert_eq!(changed, 1);
    let names: Vec<String> = db
        .select(schema.department.name)
        .from(schema.department)
        .all();
    assert_eq!(names, ["Research"]);
}

#[test]
fn table_metadata_lists_references() {
    let references = |table: &'static drizzle::core::TableRef| {
        let mut names = table.dependency_names.to_vec();
        names.sort_unstable();
        let keys: Vec<_> = table
            .foreign_keys
            .iter()
            .map(|key| (key.source_columns, key.target_table, key.target_columns))
            .collect();
        (names, keys)
    };
    let (names, keys) = references(&<Department as DrizzleTable>::TABLE_REF);
    assert!(names.is_empty() && keys.is_empty());

    let (names, keys) = references(&<Employee as DrizzleTable>::TABLE_REF);
    assert_eq!(names, ["departments", "employees"]);
    let id: &[&str] = &["id"];
    assert_eq!(
        keys,
        [
            (&["department_id"][..], "departments", id),
            (&["manager_id"][..], "employees", id),
        ]
    );

    let (names, keys) = references(&<Project as DrizzleTable>::TABLE_REF);
    assert_eq!(names, ["employees"]);
    assert_eq!(keys, [(&["lead_id"][..], "employees", id)]);
}

#[SQLiteView(query(
    select(Employee::id),
    from(Employee),
    filter(and([
        eq(is_null(Employee::manager_id), true),
        not(gte(Employee::manager_id, 21i64)),
        not_between(Employee::manager_id, -5, 1),
    ])),
    limit(3),
    offset(1),
))]
struct OperandsView {
    #[column(name = "odd\"id")]
    id: i32,
}

#[test]
fn view_query_operands_are_closed() {
    assert_eq!(
        OperandsView::VIEW_DEFINITION_SQL,
        r#"SELECT "employees"."id" AS "odd""id" FROM "employees" WHERE (("employees"."manager_id" IS NULL) = 1 AND NOT ("employees"."manager_id" >= 21) AND "employees"."manager_id" NOT BETWEEN -5 AND 1) LIMIT 3 OFFSET 1"#
    );
}
