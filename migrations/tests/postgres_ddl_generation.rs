//! PostgreSQL DDL generation tests
//!
//! These tests verify that the PostgreSQL migration generator correctly generates
//! SQL statements for CREATE TABLE, DROP TABLE, indexes, constraints, etc.
//! They mirror the test patterns from drizzle-orm's drizzle-kit tests.

use drizzle_migrations::postgres::{
    PostgresDDL,
    collection::diff_ddl,
    ddl::{
        CheckConstraint, Column, Enum, ForeignKey, Generated, GeneratedType, Index, IndexColumn,
        Opclass, Policy, PrimaryKey, Role, Schema, Sequence, Table, UniqueConstraint, View,
    },
    statements::Generator as PostgresGenerator,
};
use std::borrow::Cow;

// =============================================================================
// Helper Functions
// =============================================================================

/// Generate SQL statements from the diff between two DDL states
fn diff_to_sql(from: &PostgresDDL, to: &PostgresDDL) -> Vec<String> {
    let diffs = diff_ddl(from, to);
    let generator = PostgresGenerator::new().with_breakpoints(false);
    generator.generate(&diffs)
}

/// Normalize a CREATE TABLE statement by sorting the column definition lines.
///
/// Splits the body of a `CREATE TABLE ... (\n\t...\n);` into individual
/// tab-delimited lines, sorts them, and reassembles. This makes assertions
/// deterministic regardless of column iteration order.
fn normalize_create_table(sql: &str) -> String {
    // Format: CREATE TABLE "name" (\n\t<lines joined by ,\n\t>\n);
    let Some(paren_start) = sql.find("(\n\t") else {
        return sql.to_string();
    };
    let header = &sql[..paren_start + 1]; // includes '('
    let body = &sql[paren_start + 3..sql.len() - 3]; // strip "(\n\t" prefix and "\n);" suffix
    let mut lines: Vec<&str> = body.split(",\n\t").collect();
    lines.sort();
    format!("{}\n\t{}\n);", header, lines.join(",\n\t"))
}

/// Helper to create a basic column
fn column(table: &str, name: &str, sql_type: &str) -> Column {
    Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Owned(table.to_string()),
        name: Cow::Owned(name.to_string()),
        sql_type: Cow::Owned(sql_type.to_string()),
        type_schema: None,
        not_null: false,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    }
}

/// Helper to create a NOT NULL column
fn column_not_null(table: &str, name: &str, sql_type: &str) -> Column {
    Column {
        not_null: true,
        ..column(table, name, sql_type)
    }
}

/// Helper to create a table
fn table(name: &str) -> Table {
    Table {
        schema: Cow::Borrowed("public"),
        name: Cow::Owned(name.to_string()),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: None,
        comment: None,
    }
}

/// Helper to create a primary key
fn primary_key(table_name: &str, columns: Vec<&str>) -> PrimaryKey {
    let pk_name = format!("{}_pkey", table_name);
    PrimaryKey::from_strings(
        "public".to_string(),
        table_name.to_string(),
        pk_name,
        columns.into_iter().map(|s| s.to_string()).collect(),
    )
}

/// Helper to create a foreign key
fn foreign_key(
    table_name: &str,
    name: &str,
    columns: Vec<&str>,
    ref_table: &str,
    ref_columns: Vec<&str>,
) -> ForeignKey {
    ForeignKey::from_strings(
        "public".to_string(),
        table_name.to_string(),
        name.to_string(),
        columns.into_iter().map(|s| s.to_string()).collect(),
        "public".to_string(),
        ref_table.to_string(),
        ref_columns.into_iter().map(|s| s.to_string()).collect(),
    )
}

/// Helper to create an index
fn index(table_name: &str, name: &str, columns: Vec<&str>) -> Index {
    Index {
        schema: Cow::Borrowed("public"),
        table: Cow::Owned(table_name.to_string()),
        name: Cow::Owned(name.to_string()),
        name_explicit: false,
        columns: columns
            .into_iter()
            .map(|c| IndexColumn {
                value: Cow::Owned(c.to_string()),
                is_expression: false,
                asc: true,
                nulls_first: false,
                opclass: None,
            })
            .collect(),
        method: None,
        is_unique: false,
        concurrently: false,
        where_clause: None,
        with: None,
    }
}

/// Helper to create a unique index
fn unique_index(table_name: &str, name: &str, columns: Vec<&str>) -> Index {
    Index {
        is_unique: true,
        ..index(table_name, name, columns)
    }
}

/// Helper to create a unique constraint
fn unique_constraint(table_name: &str, name: &str, columns: Vec<&str>) -> UniqueConstraint {
    UniqueConstraint::from_strings(
        "public".to_string(),
        table_name.to_string(),
        name.to_string(),
        columns.into_iter().map(|s| s.to_string()).collect(),
    )
}

// =============================================================================
// CREATE TABLE Tests
// =============================================================================

#[test]
fn test_create_table_basic() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "name", "text"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\t\"name\" text NOT NULL\n);"
        ),
        "Unexpected CREATE TABLE SQL: {}",
        sql[0]
    );
}

#[test]
fn test_create_table_with_storage_attrs() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    let mut events = table("events");
    events.is_unlogged = Some(true);
    events.inherits = Some(Cow::Borrowed("base_events"));
    events.tablespace = Some(Cow::Borrowed("fast_storage"));
    to.tables.push(events);
    to.columns.push(column_not_null("events", "id", "integer"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0],
        "CREATE UNLOGGED TABLE \"events\" (\n\t\"id\" integer NOT NULL\n) INHERITS (\"base_events\") TABLESPACE \"fast_storage\";"
    );
}

#[test]
fn test_create_table_with_primary_key() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "name", "text"));
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\t\"name\" text NOT NULL,\n\tPRIMARY KEY(\"id\")\n);"
        ),
        "Unexpected CREATE TABLE with PK SQL: {}",
        sql[0]
    );
}

#[test]
fn test_create_table_composite_pk() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("order_items"));
    to.columns
        .push(column_not_null("order_items", "order_id", "integer"));
    to.columns
        .push(column_not_null("order_items", "product_id", "integer"));
    to.columns
        .push(column_not_null("order_items", "quantity", "integer"));

    let pk = PrimaryKey::from_strings(
        "public".to_string(),
        "order_items".to_string(),
        "order_items_pkey".to_string(),
        vec!["order_id".to_string(), "product_id".to_string()],
    );
    to.pks.push(pk);

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"order_items\" (\n\t\"order_id\" integer NOT NULL,\n\t\"product_id\" integer NOT NULL,\n\t\"quantity\" integer NOT NULL,\n\tPRIMARY KEY(\"order_id\", \"product_id\")\n);"
        ),
        "Unexpected composite PK SQL: {}",
        sql[0]
    );
}

#[test]
fn test_create_table_with_foreign_key() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Create users table
    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    // Create posts table with foreign key
    to.tables.push(table("posts"));
    to.columns.push(column_not_null("posts", "id", "integer"));
    to.columns
        .push(column_not_null("posts", "author_id", "integer"));
    to.pks.push(primary_key("posts", vec!["id"]));
    to.fks.push(foreign_key(
        "posts",
        "posts_author_fk",
        vec!["author_id"],
        "users",
        vec!["id"],
    ));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 2);

    // Find the posts SQL (which has FK)
    let posts_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"posts\""))
        .unwrap();
    let users_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"users\""))
        .unwrap();

    assert_eq!(
        *users_sql,
        "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\")\n);",
        "Unexpected users table SQL"
    );
    // Column order may vary
    let expected_v1 = "CREATE TABLE \"posts\" (\n\t\"id\" integer NOT NULL,\n\t\"author_id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\"),\n\tCONSTRAINT \"posts_author_fk\" FOREIGN KEY (\"author_id\") REFERENCES \"users\"(\"id\")\n);";
    let expected_v2 = "CREATE TABLE \"posts\" (\n\t\"author_id\" integer NOT NULL,\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\"),\n\tCONSTRAINT \"posts_author_fk\" FOREIGN KEY (\"author_id\") REFERENCES \"users\"(\"id\")\n);";
    assert!(
        *posts_sql == expected_v1 || *posts_sql == expected_v2,
        "Unexpected posts table SQL with FK: {}",
        posts_sql
    );
}

#[test]
fn test_foreign_key_on_delete_cascade() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    to.tables.push(table("posts"));
    to.columns.push(column_not_null("posts", "id", "integer"));
    to.columns
        .push(column_not_null("posts", "author_id", "integer"));
    to.pks.push(primary_key("posts", vec!["id"]));

    let mut fk = foreign_key(
        "posts",
        "posts_author_fk",
        vec!["author_id"],
        "users",
        vec!["id"],
    );
    fk.on_delete = Some(Cow::Borrowed("CASCADE"));
    to.fks.push(fk);

    let sql = diff_to_sql(&from, &to);

    let posts_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"posts\""))
        .unwrap();

    // Column order may vary
    let expected_v1 = "CREATE TABLE \"posts\" (\n\t\"id\" integer NOT NULL,\n\t\"author_id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\"),\n\tCONSTRAINT \"posts_author_fk\" FOREIGN KEY (\"author_id\") REFERENCES \"users\"(\"id\") ON DELETE CASCADE\n);";
    let expected_v2 = "CREATE TABLE \"posts\" (\n\t\"author_id\" integer NOT NULL,\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\"),\n\tCONSTRAINT \"posts_author_fk\" FOREIGN KEY (\"author_id\") REFERENCES \"users\"(\"id\") ON DELETE CASCADE\n);";
    assert!(
        *posts_sql == expected_v1 || *posts_sql == expected_v2,
        "Unexpected FK with CASCADE SQL: {}",
        posts_sql
    );
}

#[test]
fn test_foreign_key_actions_are_canonicalized() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    to.tables.push(table("posts"));
    to.columns.push(column_not_null("posts", "id", "integer"));
    to.columns
        .push(column_not_null("posts", "author_id", "integer"));
    to.pks.push(primary_key("posts", vec!["id"]));

    let mut fk = foreign_key(
        "posts",
        "posts_author_fk",
        vec!["author_id"],
        "users",
        vec!["id"],
    );
    fk.on_delete = Some(Cow::Borrowed("set null"));
    fk.on_update = Some(Cow::Borrowed("cascade"));
    to.fks.push(fk);

    let sql = diff_to_sql(&from, &to);
    let posts_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"posts\""))
        .unwrap();

    assert!(
        posts_sql.contains("ON DELETE SET NULL ON UPDATE CASCADE"),
        "expected canonical FK action order, got: {posts_sql}"
    );
}

#[test]
fn test_create_table_with_unique_constraint() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "email", "text"));
    to.pks.push(primary_key("users", vec!["id"]));
    to.uniques.push(unique_constraint(
        "users",
        "users_email_unique",
        vec!["email"],
    ));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\t\"email\" text NOT NULL,\n\tPRIMARY KEY(\"id\"),\n\tCONSTRAINT \"users_email_unique\" UNIQUE(\"email\")\n);"
        ),
        "Unexpected CREATE TABLE with unique constraint SQL: {}",
        sql[0]
    );
}

#[test]
fn test_create_table_with_deferrable_fk_and_composite_unique() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("parents"));
    to.columns
        .push(column_not_null("parents", "tenant_id", "integer"));
    to.columns.push(column_not_null("parents", "id", "integer"));

    to.tables.push(table("children"));
    to.columns
        .push(column_not_null("children", "tenant_id", "integer"));
    to.columns
        .push(column_not_null("children", "parent_id", "integer"));
    to.columns.push(column_not_null("children", "slug", "text"));

    let mut fk = foreign_key(
        "children",
        "children_parent_fkey",
        vec!["tenant_id", "parent_id"],
        "parents",
        vec!["tenant_id", "id"],
    );
    fk.deferrable = true;
    fk.initially_deferred = true;
    to.fks.push(fk);

    let mut unique = unique_constraint(
        "children",
        "children_tenant_slug_key",
        vec!["tenant_id", "slug"],
    );
    unique.deferrable = true;
    unique.initially_deferred = true;
    to.uniques.push(unique);

    let sql = diff_to_sql(&from, &to);
    let child_sql = sql
        .iter()
        .find(|stmt| stmt.contains("CREATE TABLE \"children\""))
        .expect("children create table");

    assert!(child_sql.contains(
        "CONSTRAINT \"children_parent_fkey\" FOREIGN KEY (\"tenant_id\", \"parent_id\") REFERENCES \"parents\"(\"tenant_id\", \"id\") DEFERRABLE INITIALLY DEFERRED"
    ));
    assert!(child_sql.contains(
        "CONSTRAINT \"children_tenant_slug_key\" UNIQUE(\"tenant_id\", \"slug\") DEFERRABLE INITIALLY DEFERRED"
    ));
}

#[test]
fn test_create_table_with_default() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    let mut col = column("users", "status", "text");
    col.default = Some(Cow::Borrowed("'active'"));
    to.columns.push(col);

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\t\"status\" text DEFAULT 'active'\n);"
        ),
        "Unexpected CREATE TABLE with default SQL: {}",
        sql[0]
    );
}

// =============================================================================
// DROP TABLE Tests
// =============================================================================

#[test]
fn test_drop_table() {
    let mut from = PostgresDDL::new();
    let to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(sql[0], "DROP TABLE \"users\";", "Unexpected DROP TABLE SQL");
}

#[test]
fn test_drop_and_create_table() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Drop old_table
    from.tables.push(table("old_table"));
    from.columns
        .push(column_not_null("old_table", "id", "integer"));

    // Create new_table
    to.tables.push(table("new_table"));
    to.columns
        .push(column_not_null("new_table", "id", "integer"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 2);

    let drop_sql = sql.iter().find(|s| s.contains("DROP TABLE")).unwrap();
    let create_sql = sql.iter().find(|s| s.contains("CREATE TABLE")).unwrap();

    assert_eq!(
        *drop_sql, "DROP TABLE \"old_table\";",
        "Unexpected DROP TABLE SQL"
    );
    assert_eq!(
        *create_sql, "CREATE TABLE \"new_table\" (\n\t\"id\" integer NOT NULL\n);",
        "Unexpected CREATE TABLE SQL"
    );
}

// =============================================================================
// INDEX Tests
// =============================================================================

#[test]
fn test_create_index() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Table exists in both
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column_not_null("users", "email", "text"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "email", "text"));

    // New index in 'to'
    to.indexes
        .push(index("users", "users_email_idx", vec!["email"]));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "CREATE INDEX \"users_email_idx\" ON \"users\"(\"email\");",
        "Unexpected CREATE INDEX SQL"
    );
}

#[test]
fn test_create_unique_index() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column_not_null("users", "email", "text"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "email", "text"));
    to.indexes.push(unique_index(
        "users",
        "users_email_unique_idx",
        vec!["email"],
    ));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "CREATE UNIQUE INDEX \"users_email_unique_idx\" ON \"users\"(\"email\");",
        "Unexpected CREATE UNIQUE INDEX SQL"
    );
}

#[test]
fn test_create_index_with_method_opclass_where_and_with() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column("users", "email", "text"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column("users", "email", "text"));

    let mut idx = index("users", "users_email_idx", vec!["email"]);
    idx.method = Some(Cow::Borrowed("btree"));
    idx.where_clause = Some(Cow::Borrowed("email IS NOT NULL"));
    idx.with = Some(Cow::Borrowed("fillfactor = 80"));
    idx.columns[0].opclass = Some(Opclass::new("text_pattern_ops"));
    to.indexes.push(idx);

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0],
        "CREATE INDEX \"users_email_idx\" ON \"users\" USING btree(\"email\" text_pattern_ops) WITH (fillfactor = 80) WHERE email IS NOT NULL;"
    );
}

#[test]
fn test_drop_index() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column_not_null("users", "email", "text"));
    from.indexes
        .push(index("users", "users_email_idx", vec!["email"]));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "email", "text"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "DROP INDEX \"users_email_idx\";",
        "Unexpected DROP INDEX SQL"
    );
}

// =============================================================================
// COLUMN Tests
// =============================================================================

#[test]
fn test_add_column() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "email", "text"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "ALTER TABLE \"users\" ADD COLUMN \"email\" text NOT NULL;",
        "Unexpected ADD COLUMN SQL"
    );
}

#[test]
fn test_drop_column() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column_not_null("users", "email", "text"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "ALTER TABLE \"users\" DROP COLUMN \"email\";",
        "Unexpected DROP COLUMN SQL"
    );
}

// =============================================================================
// ENUM Tests
// =============================================================================

#[test]
fn test_create_enum() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.enums.push(Enum {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("status"),
        values: Cow::Borrowed(&[
            Cow::Borrowed("active"),
            Cow::Borrowed("inactive"),
            Cow::Borrowed("pending"),
        ]),
    });

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "CREATE TYPE \"status\" AS ENUM ('active', 'inactive', 'pending');",
        "Unexpected CREATE TYPE SQL"
    );
}

#[test]
fn test_drop_enum() {
    let mut from = PostgresDDL::new();
    let to = PostgresDDL::new();

    from.enums.push(Enum {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("status"),
        values: Cow::Borrowed(&[Cow::Borrowed("active"), Cow::Borrowed("inactive")]),
    });

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(sql[0], "DROP TYPE \"status\";", "Unexpected DROP TYPE SQL");
}

// =============================================================================
// Column Types Tests
// =============================================================================

#[test]
fn test_column_types() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("all_types"));
    to.columns
        .push(column_not_null("all_types", "id", "serial"));
    to.columns
        .push(column_not_null("all_types", "small", "smallint"));
    to.columns
        .push(column_not_null("all_types", "big", "bigint"));
    to.columns.push(column("all_types", "real_val", "real"));
    to.columns
        .push(column("all_types", "double_val", "double precision"));
    to.columns.push(column("all_types", "text_val", "text"));
    to.columns
        .push(column("all_types", "varchar_val", "varchar(255)"));
    to.columns.push(column("all_types", "char_val", "char(10)"));
    to.columns.push(column("all_types", "bool_val", "boolean"));
    to.columns
        .push(column("all_types", "timestamp_val", "timestamp"));
    to.columns
        .push(column("all_types", "timestamptz_val", "timestamptz"));
    to.columns.push(column("all_types", "date_val", "date"));
    to.columns.push(column("all_types", "time_val", "time"));
    to.columns.push(column("all_types", "json_val", "json"));
    to.columns.push(column("all_types", "jsonb_val", "jsonb"));
    to.columns.push(column("all_types", "uuid_val", "uuid"));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    let expected = "CREATE TABLE \"all_types\" (\n\
        \t\"id\" serial NOT NULL,\n\
        \t\"small\" smallint NOT NULL,\n\
        \t\"big\" bigint NOT NULL,\n\
        \t\"real_val\" real,\n\
        \t\"double_val\" double precision,\n\
        \t\"text_val\" text,\n\
        \t\"varchar_val\" varchar(255),\n\
        \t\"char_val\" char(10),\n\
        \t\"bool_val\" boolean,\n\
        \t\"timestamp_val\" timestamp,\n\
        \t\"timestamptz_val\" timestamptz,\n\
        \t\"date_val\" date,\n\
        \t\"time_val\" time,\n\
        \t\"json_val\" json,\n\
        \t\"jsonb_val\" jsonb,\n\
        \t\"uuid_val\" uuid\n\
        );";
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(expected),
        "Unexpected column types SQL: {}",
        sql[0]
    );
}

// =============================================================================
// No-Diff Tests
// =============================================================================

#[test]
fn test_no_diff_for_identical_schemas() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Same schema in both
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column_not_null("users", "name", "text"));
    from.pks.push(primary_key("users", vec!["id"]));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column_not_null("users", "name", "text"));
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    assert!(
        sql.is_empty(),
        "Expected no diff for identical schemas, got: {:?}",
        sql
    );
}

// =============================================================================
// Schema Tests
// =============================================================================

#[test]
fn test_create_table_in_custom_schema() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Create table in custom schema
    to.tables.push(Table {
        schema: Cow::Borrowed("myschema"),
        name: Cow::Borrowed("users"),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: None,
        comment: None,
    });
    to.columns.push(Column {
        schema: Cow::Borrowed("myschema"),
        table: Cow::Borrowed("users"),
        name: Cow::Borrowed("id"),
        sql_type: Cow::Borrowed("integer"),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        sql[0], "CREATE TABLE \"myschema\".\"users\" (\n\t\"id\" integer NOT NULL\n);",
        "Unexpected custom schema SQL"
    );
}

#[test]
fn test_create_multiple_tables() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    to.tables.push(table("posts"));
    to.columns.push(column_not_null("posts", "id", "integer"));
    to.pks.push(primary_key("posts", vec!["id"]));

    to.tables.push(table("comments"));
    to.columns
        .push(column_not_null("comments", "id", "integer"));
    to.pks.push(primary_key("comments", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 3);

    let users_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"users\""))
        .unwrap();
    let posts_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"posts\""))
        .unwrap();
    let comments_sql = sql
        .iter()
        .find(|s| s.contains("CREATE TABLE \"comments\""))
        .unwrap();

    assert_eq!(
        *users_sql,
        "CREATE TABLE \"users\" (\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\")\n);",
        "Unexpected users SQL"
    );
    assert_eq!(
        *posts_sql,
        "CREATE TABLE \"posts\" (\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\")\n);",
        "Unexpected posts SQL"
    );
    assert_eq!(
        *comments_sql,
        "CREATE TABLE \"comments\" (\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\")\n);",
        "Unexpected comments SQL"
    );
}

// =============================================================================
// Self-Referencing Foreign Key Tests
// =============================================================================

#[test]
fn test_self_referencing_fk() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("categories"));
    to.columns
        .push(column_not_null("categories", "id", "integer"));
    to.columns
        .push(column("categories", "parent_id", "integer"));
    to.pks.push(primary_key("categories", vec!["id"]));
    to.fks.push(foreign_key(
        "categories",
        "categories_parent_fk",
        vec!["parent_id"],
        "categories",
        vec!["id"],
    ));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 1);
    assert_eq!(
        normalize_create_table(&sql[0]),
        normalize_create_table(
            "CREATE TABLE \"categories\" (\n\
            \t\"id\" integer NOT NULL,\n\
            \t\"parent_id\" integer,\n\
            \tPRIMARY KEY(\"id\"),\n\
            \tCONSTRAINT \"categories_parent_fk\" FOREIGN KEY (\"parent_id\") REFERENCES \"categories\"(\"id\")\n\
            );"
        ),
        "Unexpected self-referencing FK SQL: {}",
        sql[0]
    );
}

// =============================================================================
// Generated Column Tests
// =============================================================================

/// Test adding a generated expression to an existing column uses RecreateColumn
#[test]
fn test_add_generated_column_expression() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // From: table with a regular column
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column("users", "first_name", "text"));
    from.columns.push(column("users", "last_name", "text"));
    from.columns.push(column("users", "full_name", "text")); // Regular column
    from.pks.push(primary_key("users", vec!["id"]));

    // To: same table but full_name is now a generated column
    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column("users", "first_name", "text"));
    to.columns.push(column("users", "last_name", "text"));

    // full_name as generated column
    let mut full_name_col = column("users", "full_name", "text");
    full_name_col.generated = Some(Generated {
        expression: Cow::Borrowed("first_name || ' ' || last_name"),
        gen_type: GeneratedType::Stored,
    });
    to.columns.push(full_name_col);
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    // DROP + ADD come back as separate single-command statements.
    assert_eq!(sql.len(), 2, "Expected 2 SQL statements, got: {:?}", sql);
    assert_eq!(sql[0], "ALTER TABLE \"users\" DROP COLUMN \"full_name\";");
    assert_eq!(
        sql[1],
        "ALTER TABLE \"users\" ADD COLUMN \"full_name\" text GENERATED ALWAYS AS (first_name || ' ' || last_name) STORED;",
        "Unexpected generated column recreation SQL: {}",
        sql[1]
    );
}

/// Test adding a virtual generated expression renders VIRTUAL
#[test]
fn test_add_virtual_generated_column_expression() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column("users", "name", "text"));
    from.columns.push(column("users", "name_len", "integer"));
    from.pks.push(primary_key("users", vec!["id"]));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column("users", "name", "text"));

    let mut name_len_col = column("users", "name_len", "integer");
    name_len_col.generated = Some(Generated {
        expression: Cow::Borrowed("length(name)"),
        gen_type: GeneratedType::Virtual,
    });
    to.columns.push(name_len_col);
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(sql.len(), 2, "Expected 2 SQL statements, got: {:?}", sql);
    assert_eq!(sql[0], "ALTER TABLE \"users\" DROP COLUMN \"name_len\";");
    assert_eq!(
        sql[1],
        "ALTER TABLE \"users\" ADD COLUMN \"name_len\" integer GENERATED ALWAYS AS (length(name)) VIRTUAL;",
        "Unexpected virtual generated column recreation SQL: {}",
        sql[1]
    );
}

#[test]
fn test_drop_policy_sql_is_well_formed() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    // Keep table present in both schemas; only policy is removed.
    from.tables.push(Table::new("auth", "users"));
    from.columns
        .push(Column::new("auth", "users", "id", "integer").not_null());
    from.pks.push(PrimaryKey::from_strings(
        "auth".to_string(),
        "users".to_string(),
        "users_pkey".to_string(),
        vec!["id".to_string()],
    ));
    from.policies
        .push(Policy::new("auth", "users", "users_rls_policy"));

    to.tables.push(Table::new("auth", "users"));
    to.columns
        .push(Column::new("auth", "users", "id", "integer").not_null());
    to.pks.push(PrimaryKey::from_strings(
        "auth".to_string(),
        "users".to_string(),
        "users_pkey".to_string(),
        vec!["id".to_string()],
    ));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(sql.len(), 1, "Expected one DROP POLICY statement: {sql:?}");
    assert_eq!(
        sql[0],
        "DROP POLICY \"users_rls_policy\" ON \"auth\".\"users\";"
    );
}

#[test]
fn test_drop_policy_sql_public_schema_no_prefix() {
    let mut from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.pks.push(primary_key("users", vec!["id"]));
    from.policies
        .push(Policy::new("public", "users", "users_public_policy"));

    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(sql.len(), 1, "Expected one DROP POLICY statement: {sql:?}");
    assert_eq!(sql[0], "DROP POLICY \"users_public_policy\" ON \"users\";");
}

#[test]
fn test_create_index_concurrently_sql() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns.push(column("users", "email", "text"));
    from.pks.push(primary_key("users", vec!["id"]));

    let mut to = from.clone();
    let mut idx = index("users", "users_email_concurrent_idx", vec!["email"]);
    idx.concurrently = true;
    to.indexes.push(idx);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(sql.len(), 1, "Expected one CREATE INDEX statement: {sql:?}");
    assert_eq!(
        sql[0],
        "CREATE INDEX CONCURRENTLY \"users_email_concurrent_idx\" ON \"users\"(\"email\");"
    );
}

#[test]
fn test_first_migration_emits_index_rls_and_policy_after_table() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    let mut users = table("users");
    users.is_rls_enabled = Some(true);
    to.tables.push(users);
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns.push(column("users", "email", "text"));
    to.pks.push(primary_key("users", vec!["id"]));
    to.indexes
        .push(unique_index("users", "users_email_idx", vec!["email"]));
    let mut policy = Policy::new("public", "users", "users_policy");
    policy.as_clause = Some(Cow::Borrowed("permissive"));
    policy.for_clause = Some(Cow::Borrowed("select"));
    policy.to = Some(vec![Cow::Borrowed("public")]);
    policy.using = Some(Cow::Borrowed("true"));
    to.policies.push(policy);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(sql.len(), 4, "expected table, index, RLS, policy: {sql:?}");
    assert!(sql[0].starts_with("CREATE TABLE \"users\""));
    assert_eq!(
        sql[1],
        "CREATE UNIQUE INDEX \"users_email_idx\" ON \"users\"(\"email\");"
    );
    assert_eq!(sql[2], "ALTER TABLE \"users\" ENABLE ROW LEVEL SECURITY;");
    assert_eq!(
        sql[3],
        "CREATE POLICY \"users_policy\" ON \"users\" AS PERMISSIVE FOR SELECT TO PUBLIC USING (true);"
    );
}

#[test]
fn test_table_unlogged_toggle_generates_alter_table() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("events"));
    from.columns
        .push(column_not_null("events", "id", "integer"));

    let mut to = from.clone();
    to.tables.list_mut()[0].is_unlogged = Some(true);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(sql, vec!["ALTER TABLE \"events\" SET UNLOGGED;"]);

    let sql = diff_to_sql(&to, &from);
    assert_eq!(sql, vec!["ALTER TABLE \"events\" SET LOGGED;"]);
}

#[test]
fn test_table_tablespace_change_generates_alter_table() {
    let mut from = PostgresDDL::new();
    let mut events = table("events");
    events.tablespace = Some(Cow::Borrowed("slow_storage"));
    from.tables.push(events);
    from.columns
        .push(column_not_null("events", "id", "integer"));

    let mut to = from.clone();
    to.tables.list_mut()[0].tablespace = Some(Cow::Borrowed("fast_storage"));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec!["ALTER TABLE \"events\" SET TABLESPACE \"fast_storage\";"]
    );
}

#[test]
fn test_table_comment_change_and_removal_generates_comment_on() {
    let mut from = PostgresDDL::new();
    let mut users = table("users");
    users.comment = Some(Cow::Borrowed("Old docs"));
    from.tables.push(users);

    let mut to = from.clone();
    to.tables.list_mut()[0].comment = Some(Cow::Borrowed("It's documented"));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec!["COMMENT ON TABLE \"users\" IS 'It''s documented';"]
    );

    let mut removed = to.clone();
    removed.tables.list_mut()[0].comment = None;
    let sql = diff_to_sql(&to, &removed);
    assert_eq!(sql, vec!["COMMENT ON TABLE \"users\" IS NULL;"]);
}

#[test]
fn test_create_policy_on_existing_table() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));

    let mut to = from.clone();
    let mut policy = Policy::new("public", "users", "users_select_policy");
    policy.for_clause = Some(Cow::Borrowed("select"));
    policy.using = Some(Cow::Borrowed("id > 0"));
    to.policies.push(policy);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "CREATE POLICY \"users_select_policy\" ON \"users\" AS PERMISSIVE FOR SELECT USING (id > 0);"
        ]
    );
}

#[test]
fn test_circular_created_foreign_keys_are_deferred() {
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();

    to.tables.push(table("a"));
    to.columns.push(column_not_null("a", "id", "integer"));
    to.columns.push(column("a", "b_id", "integer"));
    to.pks.push(primary_key("a", vec!["id"]));
    to.fks
        .push(foreign_key("a", "a_b_fk", vec!["b_id"], "b", vec!["id"]));

    to.tables.push(table("b"));
    to.columns.push(column_not_null("b", "id", "integer"));
    to.columns.push(column("b", "a_id", "integer"));
    to.pks.push(primary_key("b", vec!["id"]));
    to.fks
        .push(foreign_key("b", "b_a_fk", vec!["a_id"], "a", vec!["id"]));

    let sql = diff_to_sql(&from, &to);

    assert_eq!(
        sql.len(),
        4,
        "expected two creates then two FK alters: {sql:?}"
    );
    assert!(sql[0].starts_with("CREATE TABLE "));
    assert!(sql[1].starts_with("CREATE TABLE "));
    assert!(
        !sql[0].contains("FOREIGN KEY"),
        "first table should not inline cycle FK: {}",
        sql[0]
    );
    assert!(
        !sql[1].contains("FOREIGN KEY"),
        "second table should not inline cycle FK: {}",
        sql[1]
    );
    assert!(
        sql[2].starts_with("ALTER TABLE ") && sql[2].contains(" ADD CONSTRAINT "),
        "first deferred FK missing: {}",
        sql[2]
    );
    assert!(
        sql[3].starts_with("ALTER TABLE ") && sql[3].contains(" ADD CONSTRAINT "),
        "second deferred FK missing: {}",
        sql[3]
    );
}

// =============================================================================
// Alter statements for previously-silent entity kinds (Index, PK, Check,
// Policy, Sequence, Role)
// =============================================================================

#[test]
fn test_alter_index_recreates() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "email", "text"));
    from.indexes
        .push(index("users", "users_email_idx", vec!["email"]));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "email", "text"));
    to.indexes
        .push(unique_index("users", "users_email_idx", vec!["email"]));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "DROP INDEX \"users_email_idx\";".to_string(),
            "CREATE UNIQUE INDEX \"users_email_idx\" ON \"users\"(\"email\");".to_string(),
        ]
    );
}

#[test]
fn test_alter_index_respects_concurrently() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "email", "text"));
    let mut old_index = index("users", "users_email_idx", vec!["email"]);
    old_index.concurrently = true;
    from.indexes.push(old_index);

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "email", "text"));
    let mut new_index = unique_index("users", "users_email_idx", vec!["email"]);
    new_index.concurrently = true;
    to.indexes.push(new_index);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            // drizzle-kit never drops CONCURRENTLY: it cannot run in a
            // migration transaction.
            "DROP INDEX \"users_email_idx\";".to_string(),
            "CREATE UNIQUE INDEX CONCURRENTLY \"users_email_idx\" ON \"users\"(\"email\");"
                .to_string(),
        ]
    );
}

#[test]
fn test_alter_primary_key_recreates_constraint() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.columns
        .push(column_not_null("users", "tenant_id", "integer"));
    from.pks.push(primary_key("users", vec!["id"]));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.columns
        .push(column_not_null("users", "tenant_id", "integer"));
    to.pks.push(primary_key("users", vec!["id", "tenant_id"]));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" DROP CONSTRAINT \"users_pkey\";".to_string(),
            "ALTER TABLE \"users\" ADD CONSTRAINT \"users_pkey\" PRIMARY KEY(\"id\", \"tenant_id\");"
                .to_string(),
        ]
    );
}

#[test]
fn test_alter_check_constraint_recreates() {
    let make_check = |value: &str| CheckConstraint {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("users"),
        name: Cow::Borrowed("users_age_check"),
        value: Cow::Owned(value.to_string()),
    };

    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "age", "integer"));
    from.checks.push(make_check("age > 18"));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "age", "integer"));
    to.checks.push(make_check("age > 21"));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" DROP CONSTRAINT \"users_age_check\";".to_string(),
            "ALTER TABLE \"users\" ADD CONSTRAINT \"users_age_check\" CHECK (age > 21);"
                .to_string(),
        ]
    );
}

#[test]
fn test_alter_policy_recreates() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "id", "integer"));
    let mut old_policy = Policy::new("public", "users", "users_policy");
    old_policy.using = Some(Cow::Borrowed("true"));
    from.policies.push(old_policy);

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "id", "integer"));
    let mut new_policy = Policy::new("public", "users", "users_policy");
    new_policy.using = Some(Cow::Borrowed("id > 0"));
    to.policies.push(new_policy);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "DROP POLICY \"users_policy\" ON \"users\";".to_string(),
            "CREATE POLICY \"users_policy\" ON \"users\" AS PERMISSIVE USING (id > 0);".to_string(),
        ]
    );
}

#[test]
fn test_alter_sequence_emits_changed_options() {
    let make_sequence = |increment: Option<&str>, cycle: Option<bool>| Sequence {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("order_seq"),
        increment_by: increment.map(|value| Cow::Owned(value.to_string())),
        min_value: None,
        max_value: None,
        start_with: None,
        cache_size: None,
        cycle,
    };

    let mut from = PostgresDDL::new();
    from.sequences.push(make_sequence(None, None));

    let mut to = PostgresDDL::new();
    to.sequences.push(make_sequence(Some("5"), Some(true)));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec!["ALTER SEQUENCE \"order_seq\" INCREMENT BY 5 CYCLE;".to_string()]
    );
}

#[test]
fn test_alter_role_emits_changed_flags() {
    let make_role = |create_db: bool| Role {
        name: Cow::Borrowed("app_role"),
        superuser: None,
        create_db: Some(create_db),
        create_role: None,
        inherit: None,
        can_login: None,
        replication: None,
        bypass_rls: None,
        conn_limit: None,
        password: None,
        valid_until: None,
    };

    let mut from = PostgresDDL::new();
    from.roles.push(make_role(false));

    let mut to = PostgresDDL::new();
    to.roles.push(make_role(true));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec!["ALTER ROLE \"app_role\" WITH CREATEDB;".to_string()]
    );
}

#[test]
fn a_role_is_created_and_altered_with_every_option() {
    let declared = drizzle_types::postgres::ddl::RoleDef::new("app_role")
        .superuser(true)
        .create_db(true)
        .create_role(true)
        .inherit(false)
        .can_login(true)
        .replication(true)
        .bypass_rls(true)
        .conn_limit(3)
        .password("it's")
        .valid_until("2030-01-01")
        .into_role();
    let with = |role: Role| {
        let mut ddl = PostgresDDL::new();
        ddl.roles.push(role);
        ddl
    };
    let options = "SUPERUSER CREATEDB CREATEROLE NOINHERIT LOGIN REPLICATION BYPASSRLS \
                   CONNECTION LIMIT 3 PASSWORD 'it''s' VALID UNTIL '2030-01-01'";

    assert_eq!(
        diff_to_sql(&PostgresDDL::new(), &with(declared.clone())),
        [format!("CREATE ROLE \"app_role\" WITH {options};")]
    );
    assert_eq!(
        diff_to_sql(&with(Role::new("app_role")), &with(declared.clone())),
        [format!("ALTER ROLE \"app_role\" WITH {options};")]
    );
    assert_eq!(
        diff_to_sql(&with(declared), &with(Role::new("app_role"))),
        [
            "ALTER ROLE \"app_role\" WITH NOSUPERUSER NOCREATEDB NOCREATEROLE INHERIT NOLOGIN \
          NOREPLICATION NOBYPASSRLS CONNECTION LIMIT -1 PASSWORD NULL VALID UNTIL 'infinity';"
        ]
    );
}

// =============================================================================
// Dependency-phased statement ordering
// =============================================================================

fn statement_position(sql: &[String], needle: &str) -> usize {
    sql.iter()
        .position(|statement| statement.contains(needle))
        .unwrap_or_else(|| panic!("no statement containing {needle:?} in {sql:?}"))
}

#[test]
fn test_drop_schema_with_tables_drops_tables_first() {
    let mut from = PostgresDDL::new();
    from.schemas.push(Schema::new("app"));
    let mut users = table("users");
    users.schema = Cow::Borrowed("app");
    from.tables.push(users);
    let mut id = column_not_null("users", "id", "integer");
    id.schema = Cow::Borrowed("app");
    from.columns.push(id);

    let to = PostgresDDL::new();

    let sql = diff_to_sql(&from, &to);
    let drop_table = statement_position(&sql, "DROP TABLE \"app\".\"users\";");
    let drop_schema = statement_position(&sql, "DROP SCHEMA \"app\";");
    assert!(
        drop_table < drop_schema,
        "DROP TABLE must precede DROP SCHEMA: {sql:?}"
    );
}

#[test]
fn test_drop_enum_and_table_using_it_drops_table_first() {
    let mut from = PostgresDDL::new();
    from.enums.push(Enum::from_strings(
        "public".to_string(),
        "status".to_string(),
        vec!["active".to_string()],
    ));
    from.tables.push(table("users"));
    let mut status_col = column("users", "status", "status");
    status_col.type_schema = Some(Cow::Borrowed("public"));
    from.columns.push(status_col);

    let to = PostgresDDL::new();

    let sql = diff_to_sql(&from, &to);
    let drop_table = statement_position(&sql, "DROP TABLE \"users\";");
    let drop_type = statement_position(&sql, "DROP TYPE \"status\";");
    assert!(
        drop_table < drop_type,
        "DROP TABLE must precede DROP TYPE: {sql:?}"
    );
}

#[test]
fn test_drop_enum_while_converting_column_to_text_alters_first() {
    let mut from = PostgresDDL::new();
    from.enums.push(Enum::from_strings(
        "public".to_string(),
        "status".to_string(),
        vec!["active".to_string()],
    ));
    from.tables.push(table("users"));
    let mut status_col = column("users", "status", "status");
    status_col.type_schema = Some(Cow::Borrowed("public"));
    from.columns.push(status_col);

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "status", "text"));

    let sql = diff_to_sql(&from, &to);
    let alter_column = statement_position(&sql, "ALTER COLUMN \"status\" SET DATA TYPE text");
    let drop_type = statement_position(&sql, "DROP TYPE \"status\";");
    assert!(
        alter_column < drop_type,
        "ALTER COLUMN ... USING must precede DROP TYPE: {sql:?}"
    );
}

#[test]
fn test_drop_table_with_dependent_view_drops_view_first() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.views.push(View {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("user_ids"),
        definition: Some(Cow::Borrowed("SELECT id FROM users")),
        ..View::default()
    });

    let to = PostgresDDL::new();

    let sql = diff_to_sql(&from, &to);
    let drop_view = statement_position(&sql, "DROP VIEW \"user_ids\";");
    let drop_table = statement_position(&sql, "DROP TABLE \"users\";");
    assert!(
        drop_view < drop_table,
        "DROP VIEW must precede DROP TABLE: {sql:?}"
    );
}

#[test]
fn test_drop_fk_column_drops_constraint_and_index_first() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "id", "integer"));
    from.tables.push(table("posts"));
    from.columns.push(column_not_null("posts", "id", "integer"));
    from.columns.push(column("posts", "user_id", "integer"));
    from.fks.push(foreign_key(
        "posts",
        "posts_user_id_fkey",
        vec!["user_id"],
        "users",
        vec!["id"],
    ));
    from.indexes
        .push(index("posts", "posts_user_id_idx", vec!["user_id"]));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.tables.push(table("posts"));
    to.columns.push(column_not_null("posts", "id", "integer"));

    let sql = diff_to_sql(&from, &to);
    let drop_fk = statement_position(&sql, "DROP CONSTRAINT \"posts_user_id_fkey\";");
    let drop_index = statement_position(&sql, "DROP INDEX \"posts_user_id_idx\";");
    let drop_column = statement_position(&sql, "DROP COLUMN \"user_id\";");
    assert!(
        drop_fk < drop_column && drop_index < drop_column,
        "FK and index drops must precede the column drop: {sql:?}"
    );
}

// =============================================================================
// Adding a PK column to an existing table (no double PRIMARY KEY)
// =============================================================================

#[test]
fn test_add_pk_column_to_existing_table_uses_constraint_only() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column_not_null("users", "name", "text"));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column_not_null("users", "name", "text"));
    to.columns.push(column_not_null("users", "id", "integer"));
    to.pks.push(primary_key("users", vec!["id"]));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" ADD COLUMN \"id\" integer NOT NULL;".to_string(),
            "ALTER TABLE \"users\" ADD CONSTRAINT \"users_pkey\" PRIMARY KEY(\"id\");".to_string(),
        ],
        "existing tables must not render an inline PRIMARY KEY on ADD COLUMN"
    );
}

// =============================================================================
// Enum / custom type rendering
// =============================================================================

#[test]
fn test_enum_in_non_public_schema_renders_qualified() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "status", "text"));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    let mut status_col = column("users", "status", "status");
    status_col.type_schema = Some(Cow::Borrowed("app"));
    to.columns.push(status_col);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DATA TYPE \"app\".\"status\" USING \"status\"::\"app\".\"status\";"
                .to_string()
        ]
    );
}

#[test]
fn test_added_enum_in_non_public_schema_creates_qualified_type() {
    // An enum declared with `#[postgres_enum(schema = "auth")]` lands in the
    // snapshot with `schema: "auth"`; the diff must render the CREATE TYPE
    // schema-qualified.
    let from = PostgresDDL::new();
    let mut to = PostgresDDL::new();
    to.enums.push(Enum::from_strings(
        "auth".to_string(),
        "AuthRole".to_string(),
        vec!["Member".to_string(), "Admin".to_string()],
    ));

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec!["CREATE TYPE \"auth\".\"AuthRole\" AS ENUM ('Member', 'Admin');".to_string()]
    );
}

#[test]
fn test_enum_to_enum_change_casts_through_text() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    let mut old_col = column("users", "status", "old_status");
    old_col.type_schema = Some(Cow::Borrowed("public"));
    from.columns.push(old_col);

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    let mut new_col = column("users", "status", "new_status");
    new_col.type_schema = Some(Cow::Borrowed("public"));
    to.columns.push(new_col);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DATA TYPE new_status USING \"status\"::text::new_status;"
                .to_string()
        ]
    );
}

// =============================================================================
// UNIQUE NULLS NOT DISTINCT rendering
// =============================================================================

#[test]
fn test_unique_nulls_not_distinct_renders() {
    let mut from = PostgresDDL::new();
    from.tables.push(table("users"));
    from.columns.push(column("users", "email", "text"));

    let mut to = PostgresDDL::new();
    to.tables.push(table("users"));
    to.columns.push(column("users", "email", "text"));
    let mut unique = unique_constraint("users", "users_email_key", vec!["email"]);
    unique.nulls_not_distinct = true;
    to.uniques.push(unique);

    let sql = diff_to_sql(&from, &to);
    assert_eq!(
        sql,
        vec![
            "ALTER TABLE \"users\" ADD CONSTRAINT \"users_email_key\" UNIQUE NULLS NOT DISTINCT (\"email\");"
                .to_string()
        ]
    );
}

// =============================================================================
// Enum value removal / reorder recreates the type
// =============================================================================

#[test]
fn test_enum_reorder_recreates_type_with_column_round_trip() {
    let mut from = PostgresDDL::new();
    from.enums.push(Enum::from_strings(
        "public".to_string(),
        "status".to_string(),
        vec!["active".to_string(), "archived".to_string()],
    ));
    from.tables.push(table("users"));
    let mut status_col = column("users", "status", "status");
    status_col.type_schema = Some(Cow::Borrowed("public"));
    status_col.default = Some(Cow::Borrowed("'active'"));
    from.columns.push(status_col.clone());

    let mut to = PostgresDDL::new();
    to.enums.push(Enum::from_strings(
        "public".to_string(),
        "status".to_string(),
        vec!["archived".to_string(), "active".to_string()],
    ));
    to.tables.push(table("users"));
    to.columns.push(status_col);

    let diffs = diff_ddl(&from, &to);
    let generator = PostgresGenerator::new().with_breakpoints(false);
    let sql = generator.generate_with_ddl(&diffs, Some(&to));

    let expected = vec![
        "ALTER TABLE \"users\" ALTER COLUMN \"status\" DROP DEFAULT;".to_string(),
        "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DATA TYPE text USING \"status\"::text;"
            .to_string(),
        "DROP TYPE \"status\";".to_string(),
        "CREATE TYPE \"status\" AS ENUM ('archived', 'active');".to_string(),
        "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DATA TYPE \"status\" USING \"status\"::\"status\";"
            .to_string(),
        "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DEFAULT 'active';".to_string(),
    ];
    assert_eq!(sql, expected);
}
