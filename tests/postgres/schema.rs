//! PostgreSQL schema tests
//!
//! Schema creation is implicitly tested by all other tests via db.create().
//! These tests verify various schema configurations work correctly.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::*;
use drizzle::ddl::postgres::ddl::ViewWithOptionDef;
use drizzle::migrations::Schema as MigrationSchema;
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct ExpressionDefaults {
    #[column(DEFAULT = current_user)]
    database_user: String,
    #[column(DEFAULT = lower("DRAFT"))]
    database_label: String,
}

#[test]
fn defaults_may_be_expressions() {
    let columns = <ExpressionDefaults as DrizzleTable>::TABLE_REF.columns;
    assert!(columns.iter().all(|column| column.has_default()));
    let sql = ExpressionDefaults::ddl_sql();
    assert!(sql.contains("DEFAULT current_user"));
    assert!(sql.contains("DEFAULT lower('DRAFT')"));
}

#[PostgresView(
    NAME = "simple_view_mat",
    DEFINITION = {
        let builder = drizzle::postgres::builder::QueryBuilder::new::<SimpleSchema>();
        let SimpleSchema { simple } = SimpleSchema::new();
        builder.select((simple.id, simple.name)).from(simple)
    },
    MATERIALIZED,
    WITH_NO_DATA
)]
struct SimpleViewMat {
    id: i32,
    name: String,
}

#[PostgresTable]
struct PgCasingDefault {
    #[column(PRIMARY)]
    id: i32,
    created_at: String,
}

#[PostgresTable(NAME = "externalUsers")]
struct PgCasingExplicit {
    #[column(PRIMARY, name = "userId")]
    id: i32,
    #[column(name = "displayName")]
    display_name: String,
}

#[PostgresTable(NAME = "macro_snapshot_ddl")]
struct PgMacroSnapshotDdl {
    #[column(PRIMARY, identity(by_default))]
    id: i32,
    #[column(COLLATE = C)]
    name: String,
    #[column(generated(stored, "length(name)"))]
    name_len: i32,
    #[column(CHECK = "score >= 0")]
    score: i32,
    #[column(enum)]
    role: Role,
}

#[derive(PostgresSchema)]
struct PgMacroSnapshotSchema {
    table: PgMacroSnapshotDdl,
}

/// Macro-generated table comment.
#[PostgresTable(NAME = "macro_array_comments")]
struct PgMacroArrayComments {
    #[column(PRIMARY)]
    id: i32,
    /// Integer array comment.
    numbers: Vec<i32>,
    /// Text array comment.
    tags: Vec<String>,
}

#[derive(PostgresSchema)]
struct PgMacroArrayCommentSchema {
    table: PgMacroArrayComments,
}

#[PostgresTable(
    NAME = "macro_storage_attrs",
    UNLOGGED,
    INHERITS = "macro_parent",
    TABLESPACE = "fast_storage"
)]
struct PgMacroStorageAttrs {
    #[column(PRIMARY)]
    id: i32,
}

#[PostgresTable(NAME = "macro_constraints_parent")]
struct PgMacroConstraintParent {
    #[column(PRIMARY)]
    id: i32,
    tenant_id: i32,
}

#[PostgresTable(
    NAME = "macro_constraints_child",
    RLS,
    UNIQUE(
        columns(tenant_id, slug),
        name = "macro_child_tenant_slug_key",
        deferrable,
        initially_deferred
    ),
    CHECK(name = "macro_child_score_check", expr = "score >= 0"),
    FOREIGN_KEY(
        columns(tenant_id, parent_id),
        references(PgMacroConstraintParent, tenant_id, id),
        deferrable,
        initially_deferred
    )
)]
struct PgMacroConstraintChild {
    #[column(PRIMARY)]
    id: i32,
    tenant_id: i32,
    parent_id: i32,
    #[column(REFERENCES = PgMacroConstraintParent::id, DEFERRABLE, INITIALLY_DEFERRED)]
    parent_ref: i32,
    slug: String,
    #[column(default = "draft")]
    status: String,
    score: i32,
}

#[PostgresPolicy(
    NAME = "macro_child_policy",
    AS = "RESTRICTIVE",
    FOR = "ALL",
    TO("public", "app_user"),
    USING = "tenant_id > 0",
    WITH_CHECK = "score >= 0"
)]
struct PgMacroChildPolicy(PgMacroConstraintChild);

#[derive(PostgresSchema)]
struct PgMacroFeatureSchema {
    parent: PgMacroConstraintParent,
    child: PgMacroConstraintChild,
    storage: PgMacroStorageAttrs,
    policy: PgMacroChildPolicy,
}

#[PostgresTable(
    NAME = "macro_exec_parent",
    UNIQUE(columns(tenant_id, code), name = "macro_exec_parent_tenant_code_key")
)]
struct PgMacroExecParent {
    #[column(PRIMARY)]
    id: i32,
    tenant_id: i32,
    code: String,
}

#[PostgresTable(
    NAME = "macro_exec_child",
    RLS,
    UNIQUE(
        columns(tenant_id, slug),
        name = "macro_exec_child_tenant_slug_key",
        deferrable
    ),
    CHECK(name = "macro_exec_child_score_check", expr = "score >= 0"),
    FOREIGN_KEY(
        columns(tenant_id, parent_code),
        references(PgMacroExecParent, tenant_id, code),
        deferrable,
        initially_deferred
    )
)]
struct PgMacroExecChild {
    #[column(PRIMARY)]
    id: i32,
    tenant_id: i32,
    parent_code: String,
    #[column(REFERENCES = PgMacroExecParent::id, DEFERRABLE)]
    parent_id: i32,
    slug: String,
    #[column(default = "draft")]
    status: String,
    score: i32,
}

#[PostgresPolicy(
    NAME = "macro_exec_select_policy",
    FOR = "SELECT",
    TO("public"),
    USING = "tenant_id > 0"
)]
struct PgMacroExecSelectPolicy(PgMacroExecChild);

#[derive(PostgresSchema)]
struct PgMacroExecutableFeatureSchema {
    parent: PgMacroExecParent,
    child: PgMacroExecChild,
    policy: PgMacroExecSelectPolicy,
}

#[test]
fn postgres_macro_snapshot_carries_column_ddl_metadata() {
    let snapshot = PgMacroSnapshotSchema::new().to_snapshot();
    let drizzle::migrations::Snapshot::Postgres(snapshot) = snapshot else {
        panic!("expected postgres snapshot");
    };

    let columns = snapshot
        .ddl
        .iter()
        .filter_map(|entity| match entity {
            drizzle::migrations::postgres::PostgresEntity::Column(column) => Some(column),
            _ => None,
        })
        .collect::<Vec<_>>();

    let id = columns
        .iter()
        .find(|column| column.name == "id")
        .expect("id column");
    assert!(id.identity.is_some(), "identity metadata missing");

    let name = columns
        .iter()
        .find(|column| column.name == "name")
        .expect("name column");
    assert_eq!(name.collate.as_deref(), Some("C"));

    let name_len = columns
        .iter()
        .find(|column| column.name == "name_len")
        .expect("name_len column");
    assert!(name_len.generated.is_some(), "generated metadata missing");

    let role = columns
        .iter()
        .find(|column| column.name == "role")
        .expect("role column");
    assert_eq!(role.type_schema.as_deref(), Some("public"));

    assert!(
        snapshot.ddl.iter().any(|entity| matches!(
            entity,
            drizzle::migrations::postgres::PostgresEntity::CheckConstraint(check)
                if check.name == "macro_snapshot_ddl_score_check" && check.value == "score >= 0"
        )),
        "check constraint metadata missing"
    );
}

#[test]
fn postgres_macro_arrays_and_comments_reach_ddl_and_snapshot() {
    let table_sql = PgMacroArrayComments::ddl_sql();
    assert!(table_sql.contains("\"numbers\" INTEGER[] NOT NULL"));
    assert!(table_sql.contains("\"tags\" TEXT[] NOT NULL"));

    let statements = PgMacroArrayCommentSchema::new()
        .create_statements()
        .expect("create statements");
    assert!(statements.iter().any(|sql| {
        sql == "COMMENT ON TABLE \"macro_array_comments\" IS 'Macro-generated table comment.';"
    }));
    assert!(statements.iter().any(|sql| {
        sql == "COMMENT ON COLUMN \"macro_array_comments\".\"numbers\" IS 'Integer array comment.';"
    }));
    assert!(statements.iter().any(|sql| {
        sql == "COMMENT ON COLUMN \"macro_array_comments\".\"tags\" IS 'Text array comment.';"
    }));

    let drizzle::migrations::Snapshot::Postgres(snapshot) =
        PgMacroArrayCommentSchema::new().to_snapshot()
    else {
        panic!("expected postgres snapshot");
    };

    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::Table(table)
            if table.name == "macro_array_comments"
                && table.comment.as_deref() == Some("Macro-generated table comment.")
    )));
    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::Column(column)
            if column.table == "macro_array_comments"
                && column.name == "numbers"
                && column.sql_type == "INTEGER"
                && column.dimensions == Some(1)
                && column.comment.as_deref() == Some("Integer array comment.")
    )));
}

#[drizzle::test]
fn postgres_macro_array_columns_roundtrip(db: &mut TestDb<PgMacroArrayCommentSchema>) {
    let PgMacroArrayCommentSchema { table } = schema;

    db.insert(table)
        .values([InsertPgMacroArrayComments::new(
            1,
            vec![1, 2, 3],
            vec!["alpha".to_string(), "beta".to_string()],
        )])
        .execute();

    let row: SelectPgMacroArrayComments = db.select(()).from(table).get().expect("a row");
    assert_eq!(row.numbers, [1, 2, 3]);
    assert_eq!(row.tags, ["alpha", "beta"]);
}

#[test]
fn postgres_macro_ddl_sql_carries_table_storage_and_constraints() {
    let storage_sql = PgMacroStorageAttrs::ddl_sql();
    assert!(storage_sql.starts_with("CREATE UNLOGGED TABLE \"macro_storage_attrs\""));
    assert!(storage_sql.contains("INHERITS (\"macro_parent\")"));
    assert!(storage_sql.contains("TABLESPACE \"fast_storage\""));

    let child_sql = PgMacroConstraintChild::ddl_sql();
    assert!(child_sql.contains(
        "CONSTRAINT \"macro_child_tenant_slug_key\" UNIQUE(\"tenant_id\", \"slug\") DEFERRABLE INITIALLY DEFERRED"
    ));
    assert!(child_sql.contains("CONSTRAINT \"macro_child_score_check\" CHECK (score >= 0)"));
    assert!(child_sql.contains("DEFAULT 'draft'"));
    assert!(child_sql.contains("FOREIGN KEY (\"parent_ref\") REFERENCES \"macro_constraints_parent\"(\"id\") DEFERRABLE INITIALLY DEFERRED"));
    assert!(child_sql.contains("FOREIGN KEY (\"tenant_id\", \"parent_id\") REFERENCES \"macro_constraints_parent\"(\"tenant_id\", \"id\") DEFERRABLE INITIALLY DEFERRED"));
}

#[test]
fn postgres_macro_snapshot_carries_table_constraints_rls_policy_and_defaults() {
    let snapshot = PgMacroFeatureSchema::new().to_snapshot();
    let drizzle::migrations::Snapshot::Postgres(snapshot) = snapshot else {
        panic!("expected postgres snapshot");
    };

    let storage = snapshot
        .ddl
        .iter()
        .find_map(|entity| match entity {
            drizzle::migrations::postgres::PostgresEntity::Table(table)
                if table.name == "macro_storage_attrs" =>
            {
                Some(table)
            }
            _ => None,
        })
        .expect("storage table");
    assert_eq!(storage.is_unlogged, Some(true));
    assert_eq!(storage.inherits.as_deref(), Some("macro_parent"));
    assert_eq!(storage.tablespace.as_deref(), Some("fast_storage"));

    let child = snapshot
        .ddl
        .iter()
        .find_map(|entity| match entity {
            drizzle::migrations::postgres::PostgresEntity::Table(table)
                if table.name == "macro_constraints_child" =>
            {
                Some(table)
            }
            _ => None,
        })
        .expect("child table");
    assert_eq!(child.is_rls_enabled, Some(true));

    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::Column(column)
            if column.table == "macro_constraints_child"
                && column.name == "status"
                && column.default.as_deref() == Some("'draft'")
    )));
    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::UniqueConstraint(unique)
            if unique.name == "macro_child_tenant_slug_key"
                && unique.deferrable
                && unique.initially_deferred
    )));
    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::CheckConstraint(check)
            if check.name == "macro_child_score_check" && check.value == "score >= 0"
    )));
    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::ForeignKey(fk)
            if fk.name == "macro_constraints_child_parent_ref_fkey"
                && fk.deferrable
                && fk.initially_deferred
    )));
    assert!(snapshot.ddl.iter().any(|entity| matches!(
        entity,
        drizzle::migrations::postgres::PostgresEntity::Policy(policy)
            if policy.name == "macro_child_policy"
                && policy.as_clause.as_deref() == Some("RESTRICTIVE")
                && policy.for_clause.as_deref() == Some("ALL")
                && policy.using.as_deref() == Some("tenant_id > 0")
                && policy.with_check.as_deref() == Some("score >= 0")
    )));
}

#[test]
fn postgres_macro_create_statements_emit_rls_and_policy() {
    let statements = PgMacroFeatureSchema::new()
        .create_statements()
        .expect("create statements");

    assert!(statements.iter().any(|sql| {
        sql == "ALTER TABLE \"macro_constraints_child\" ENABLE ROW LEVEL SECURITY;"
    }));
    assert!(statements.iter().any(|sql| {
        sql.contains("CREATE POLICY \"macro_child_policy\"")
            && sql.contains(" AS RESTRICTIVE FOR ALL TO PUBLIC, \"app_user\"")
            && sql.contains("USING (tenant_id > 0)")
            && sql.contains("WITH CHECK (score >= 0)")
    }));
}

#[drizzle::test]
fn postgres_macro_feature_ddl_executes(db: &mut TestDb<PgMacroExecutableFeatureSchema>) {
    let _ = db;
    assert!(
        schema
            .create_statements()
            .expect("create statements")
            .iter()
            .any(|sql| sql.contains("CREATE POLICY \"macro_exec_select_policy\""))
    );
}

#[PostgresView(
    NAME = "simple_view_opts",
    DEFINITION = "SELECT id, name FROM simple",
    MATERIALIZED,
    WITH = ViewWithOptionDef::new().security_barrier(),
    WITH_NO_DATA,
    USING = "heap",
    TABLESPACE = "fast_storage"
)]
struct SimpleViewWithOptions {
    id: i32,
    name: String,
}

#[derive(PostgresSchema)]
struct ViewTestSchema {
    simple: Simple,
    simple_view_mat: SimpleViewMat,
}

#[drizzle::test]
fn refresh_materialized_view_populates_and_empties(db: &mut TestDb<ViewTestSchema>) {
    use drizzle::core::expr::count;
    use drizzle::postgres::builder::refresh_materialized_view;

    let ViewTestSchema {
        simple,
        simple_view_mat,
        ..
    } = schema;
    db.insert(simple)
        .values([InsertSimple::new("alpha"), InsertSimple::new("beta")])
        .execute();

    // Declared WITH_NO_DATA: unreadable until the first refresh.
    let unpopulated: drizzle::Result<i64> = result!(
        db.select(count(simple_view_mat.id))
            .from(simple_view_mat)
            .get()
    );
    assert!(unpopulated.is_err(), "{unpopulated:?}");

    db.execute(refresh_materialized_view(&simple_view_mat));
    let populated: i64 = db
        .select(count(simple_view_mat.id))
        .from(simple_view_mat)
        .get();
    assert_eq!(populated, 2);

    // Later writes stay invisible until the next refresh.
    db.insert(simple)
        .values([InsertSimple::new("gamma")])
        .execute();
    let stale: i64 = db
        .select(count(simple_view_mat.id))
        .from(simple_view_mat)
        .get();
    assert_eq!(stale, 2);

    // CONCURRENTLY needs a unique index on the view.
    db.execute(SQL::raw(
        "CREATE UNIQUE INDEX simple_view_mat_id_idx ON simple_view_mat (id)",
    ));
    db.execute(refresh_materialized_view(&simple_view_mat).concurrently());
    let fresh: i64 = db
        .select(count(simple_view_mat.id))
        .from(simple_view_mat)
        .get();
    assert_eq!(fresh, 3);

    db.execute(refresh_materialized_view(&simple_view_mat).with_no_data());
    let emptied: drizzle::Result<i64> = result!(
        db.select(count(simple_view_mat.id))
            .from(simple_view_mat)
            .get()
    );
    assert!(emptied.is_err(), "{emptied:?}");

    db.execute(refresh_materialized_view(&simple_view_mat).with_data());
    let repopulated: i64 = db
        .select(count(simple_view_mat.id))
        .from(simple_view_mat)
        .get();
    assert_eq!(repopulated, 3);
}

#[test]
fn postgres_casing_is_schema_definition_scoped() {
    let default = PgCasingDefault::new();
    assert_eq!(default.name(), "pg_casing_default");
    assert_eq!(default.created_at.name(), "created_at");

    let explicit = PgCasingExplicit::new();
    assert_eq!(explicit.name(), "externalUsers");
    assert_eq!(explicit.id.name(), "userId");
    assert_eq!(explicit.display_name.name(), "displayName");

    let sql = drizzle::postgres::builder::QueryBuilder::new::<SimpleSchema>()
        .select((default.id, default.created_at))
        .from(default)
        .to_sql()
        .sql();
    assert!(sql.contains(r#""pg_casing_default"."created_at""#));
}

#[test]
fn view_definition_with_options_sql() {
    let sql = SimpleViewWithOptions::ddl_sql();
    assert!(sql.contains("CREATE MATERIALIZED VIEW"));
    assert!(sql.contains("WITH ("));
    assert!(sql.contains("security_barrier"));
    assert!(sql.contains("WITH NO DATA"));
    assert!(sql.contains("USING"));
    assert!(sql.contains("heap"));
    assert!(sql.contains("TABLESPACE"));
    assert!(sql.contains("fast_storage"));
}

#[PostgresTable(NAME = "cycle_a")]
struct PgCycleA {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = PgCycleB::id)]
    b_id: i32,
}

#[PostgresTable(NAME = "cycle_b")]
struct PgCycleB {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = PgCycleC::id)]
    c_id: i32,
}

#[PostgresTable(NAME = "cycle_c")]
struct PgCycleC {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = PgCycleA::id)]
    a_id: i32,
}

#[derive(PostgresSchema)]
struct PgCycleSchema {
    a: PgCycleA,
    b: PgCycleB,
    c: PgCycleC,
}

/// Tables that reference each other in a cycle are a valid schema: each
/// foreign key is added once both of its tables exist.
#[drizzle::test]
fn tables_referencing_each_other_create(db: &mut TestDb<PgCycleSchema>) {
    let _ = db;
    let statements: Vec<_> = schema.create_statements().expect("create statements");
    assert!(
        statements
            .iter()
            .any(|sql| sql.contains("ALTER TABLE") && sql.contains("FOREIGN KEY")),
        "{statements:?}"
    );
}

#[PostgresView(
    query(
        select(Simple::id, Simple::name),
        from(Simple),
        filter(eq(Simple::name, "alpha")),
    ),
    NAME = "queried_view_mat",
    MATERIALIZED,
    WITH_NO_DATA
)]
struct QueriedViewMat {
    id: i32,
    name: String,
}

#[test]
fn a_materialized_view_takes_a_query_definition() {
    assert_eq!(
        QueriedViewMat::ddl_sql(),
        r#"CREATE MATERIALIZED VIEW "queried_view_mat" AS SELECT "simple"."id" AS "id", "simple"."name" AS "name" FROM "simple" WHERE "simple"."name" = 'alpha' WITH NO DATA;"#
    );
}

/// In a schema of their own, tables come after it and name it, and so do the
/// types and the tables they reference.
mod in_another_schema {
    use super::*;
    use drizzle::core::SQL;

    #[derive(PostgresEnum, Default, Clone, Copy, Debug, PartialEq)]
    #[postgres_enum(schema = "macro_ddl_test")]
    enum MixedCaseMood {
        #[default]
        Happy,
        Sad,
    }

    #[PostgresTable(
        name = "parent",
        schema = "macro_ddl_test",
        UNIQUE(columns(tenant, id), name = "parent_tenant_id_key")
    )]
    struct Parent {
        #[column(primary)]
        id: i32,
        tenant: i32,
    }

    #[PostgresTable(
        name = "child",
        schema = "macro_ddl_test",
        FOREIGN_KEY(columns(tenant, parent_id), references(Parent, tenant, id))
    )]
    struct Child {
        #[column(primary)]
        id: i32,
        #[column(references = Parent::id)]
        parent_id: i32,
        tenant: i32,
        #[column(enum)]
        mood: MixedCaseMood,
    }

    #[derive(PostgresSchema)]
    struct Schema {
        mood: MixedCaseMood,
        parent: Parent,
        child: Child,
    }

    #[derive(PostgresSchema)]
    struct Empty {}

    #[drizzle::test]
    fn create_statements_name_the_schema(db: &mut TestDb<Empty>) {
        db.database.claim("macro_ddl_test");
        let statements = Schema::default().create_statements().expect("statements");

        assert_eq!(statements[0], r#"CREATE SCHEMA "macro_ddl_test";"#);
        assert_eq!(
            statements[1],
            r#"CREATE TYPE "macro_ddl_test"."MixedCaseMood" AS ENUM ('Happy', 'Sad');"#
        );
        let child = statements
            .iter()
            .find(|sql| sql.contains(r#"TABLE "macro_ddl_test"."child""#))
            .expect("the child table");
        for expected in [
            r#""mood" "macro_ddl_test"."MixedCaseMood" NOT NULL"#,
            r#"REFERENCES "macro_ddl_test"."parent"("id")"#,
            r#"REFERENCES "macro_ddl_test"."parent"("tenant", "id")"#,
        ] {
            assert!(child.contains(expected), "{expected} in {child}");
        }

        for statement in statements {
            db.execute(SQL::raw(statement));
        }
        let types: Option<i64> = db.get(SQL::raw(
            "SELECT count(*) FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
             WHERE n.nspname = 'macro_ddl_test' AND t.typname = 'MixedCaseMood'",
        ));
        assert_eq!(types, Some(1));
    }
}
