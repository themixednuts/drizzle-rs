//! Integration tests for PostgreSQL introspection and Rust schema code generation
//!
//! These tests verify that the PostgreSQL introspection and code generation
//! correctly handle various PostgreSQL-specific types and constraints.

use drizzle_migrations::{
    parser::SchemaParser,
    postgres::{
        PostgresDDL,
        codegen::{
            CodegenOptions, generate_rust_schema, sql_type_to_rust_type,
            sql_type_to_rust_type_with_dimensions,
        },
        collection::diff_ddl,
        ddl::{
            CheckConstraint, Column, Enum, ForeignKey, Generated, GeneratedType, Identity,
            IdentityType, Index, IndexColumn, Policy, PrimaryKey, Sequence, Table,
            UniqueConstraint,
        },
        introspect::{
            RawColumnInfo, RawForeignKeyInfo, RawIndexColumnInfo, RawIndexInfo, RawPrimaryKeyInfo,
            RawTableInfo, RawUniqueInfo, process_columns, process_foreign_keys, process_indexes,
            process_primary_keys, process_tables, process_unique_constraints,
        },
    },
};
use drizzle_types::Dialect;
use std::{borrow::Cow, sync::OnceLock};

// =============================================================================
// Helper Functions
// =============================================================================

fn identity_always() -> Identity {
    Identity {
        name: Cow::Borrowed("test_seq"),
        schema: Some(Cow::Borrowed("public")),
        type_: IdentityType::Always,
        increment: None,
        min_value: None,
        max_value: None,
        start_with: None,
        cache: None,
        cycle: None,
    }
}

/// Create a PostgresDDL from introspection-like data
fn create_test_ddl() -> PostgresDDL {
    let mut ddl = PostgresDDL::new();

    // Add a users table
    ddl.tables.push(Table {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("users"),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    // Add columns for users
    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("users"),
        name: Cow::Borrowed("id"),
        sql_type: Cow::Borrowed("int4"),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(identity_always()),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("users"),
        name: Cow::Borrowed("email"),
        sql_type: Cow::Borrowed("text"),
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

    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("users"),
        name: Cow::Borrowed("bio"),
        sql_type: Cow::Borrowed("text"),
        type_schema: None,
        not_null: false,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    // Add primary key for users
    ddl.pks.push(PrimaryKey::from_strings(
        "public".to_string(),
        "users".to_string(),
        "users_pkey".to_string(),
        vec!["id".to_string()],
    ));

    // Add unique constraint for email
    ddl.uniques.push(UniqueConstraint::from_strings(
        "public".to_string(),
        "users".to_string(),
        "users_email_key".to_string(),
        vec!["email".to_string()],
    ));

    // Add a posts table
    ddl.tables.push(Table {
        schema: Cow::Borrowed("public"),
        name: Cow::Borrowed("posts"),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("posts"),
        name: Cow::Borrowed("id"),
        sql_type: Cow::Borrowed("int4"),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(identity_always()),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("posts"),
        name: Cow::Borrowed("title"),
        sql_type: Cow::Borrowed("text"),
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

    ddl.columns.push(Column {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("posts"),
        name: Cow::Borrowed("author_id"),
        sql_type: Cow::Borrowed("int4"),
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

    // Add primary key for posts
    ddl.pks.push(PrimaryKey::from_strings(
        "public".to_string(),
        "posts".to_string(),
        "posts_pkey".to_string(),
        vec!["id".to_string()],
    ));

    // Add foreign key from posts to users
    ddl.fks.push(ForeignKey {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("posts"),
        name: Cow::Borrowed("posts_author_id_fkey"),
        name_explicit: true,
        columns: Cow::Owned(vec![Cow::Borrowed("author_id")]),
        schema_to: Cow::Borrowed("public"),
        table_to: Cow::Borrowed("users"),
        columns_to: Cow::Owned(vec![Cow::Borrowed("id")]),
        on_update: Some(Cow::Borrowed("NO ACTION")),
        on_delete: Some(Cow::Borrowed("CASCADE")),
        deferrable: false,
        initially_deferred: false,
    });

    // Add an index
    ddl.indexes.push(Index {
        schema: Cow::Borrowed("public"),
        table: Cow::Borrowed("posts"),
        name: Cow::Borrowed("idx_posts_title"),
        name_explicit: false,
        columns: vec![IndexColumn::new("title")],
        is_unique: false,
        where_clause: None,
        method: Some(Cow::Borrowed("btree")),
        with: None,
        concurrently: false,
    });

    ddl
}

// =============================================================================
// Code Generation Tests
// =============================================================================

#[test]
fn test_generate_postgres_schema() {
    let ddl = create_test_ddl();
    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated PostgreSQL schema:\n{}", generated.code);

    // Verify basic structure
    assert!(
        generated
            .code
            .starts_with("//! Auto-generated PostgreSQL schema from introspection\n//!\n\nuse drizzle::postgres::prelude::*;\n"),
        "Should have expected header with doc comment and postgres imports"
    );
    let mut tables = generated.tables.clone();
    tables.sort();
    assert_eq!(
        tables,
        vec!["posts", "users"],
        "Should have exactly posts and users tables"
    );
}

/// A `nextval` default marks a serial column only when the column owns the
/// sequence; the serial kind follows the integer type.
#[test]
fn test_nextval_defaults_on_standalone_sequences_stay_defaults() {
    let column = |name: &'static str, sql_type: &'static str, default: &'static str| Column {
        schema: "public".into(),
        table: "orders".into(),
        name: name.into(),
        sql_type: sql_type.into(),
        type_schema: None,
        not_null: true,
        default: Some(default.into()),
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    };
    let mut ddl = PostgresDDL::new();
    ddl.tables.push(Table {
        schema: "public".into(),
        name: "orders".into(),
        ..Default::default()
    });
    ddl.columns
        .push(column("id", "int8", "nextval('orders_id_seq'::regclass)"));
    ddl.columns.push(column(
        "number",
        "int4",
        "nextval('order_numbers'::regclass)",
    ));
    ddl.sequences.push(Sequence {
        schema: "public".into(),
        name: "order_numbers".into(),
        increment_by: None,
        min_value: None,
        max_value: None,
        start_with: None,
        cache_size: None,
        cycle: None,
    });

    let generated = generate_rust_schema(&ddl, &CodegenOptions::default());

    assert!(
        generated.code.contains("#[column(bigserial)]"),
        "{}",
        generated.code
    );
    assert!(
        generated
            .code
            .contains(r#"#[column(default = nextval("order_numbers"))]"#),
        "{}",
        generated.code
    );
    assert!(
        !generated.code.contains("#[column(serial)]"),
        "{}",
        generated.code
    );
}

#[test]
fn test_parse_generated_postgres_code() {
    let ddl = create_test_ddl();
    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated code:\n{}", generated.code);

    // Parse with SchemaParser
    let parsed = SchemaParser::parse(&generated.code);

    // Verify dialect detection
    assert_eq!(
        parsed.dialect,
        Dialect::PostgreSQL,
        "Should detect Postgres dialect"
    );

    // Verify Users table
    let users = parsed
        .table("Users", Dialect::PostgreSQL)
        .expect("Should have Users struct");
    assert_eq!(users.attr, "#[PostgresTable]");

    let id = users.field("id").expect("Users should have id field");
    assert!(id.is_primary_key(), "id should be primary key");
    assert!(
        id.has_attr("identity(always)"),
        "id should have identity(always) attribute"
    );
    assert_eq!(id.ty, "i32", "id should be i32");

    let email = users.field("email").expect("Users should have email field");
    assert!(email.is_unique(), "email should be unique");
    assert!(!email.is_nullable(), "email should not be nullable");

    let bio = users.field("bio").expect("Users should have bio field");
    assert!(bio.is_nullable(), "bio should be nullable");
    assert_eq!(bio.ty, "Option<String>", "bio should be Option<String>");
}

#[test]
fn test_postgres_foreign_key_generation() {
    let ddl = create_test_ddl();
    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    let parsed = SchemaParser::parse(&generated.code);

    let posts = parsed
        .table("Posts", Dialect::PostgreSQL)
        .expect("Should have Posts struct");

    let author_id = posts
        .field("author_id")
        .expect("Posts should have author_id field");

    // Check FK reference
    assert_eq!(
        author_id.references(),
        Some("Users::id".into()),
        "author_id should reference Users::id"
    );

    // Check on_delete cascade (since it's not NO ACTION)
    assert_eq!(
        author_id.on_delete(),
        Some("cascade".into()),
        "author_id should have on_delete cascade"
    );
}

#[test]
fn test_postgres_codegen_new_macro_surfaces() {
    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "accounts".into(),
        is_unlogged: Some(true),
        is_temporary: None,
        inherits: None,
        tablespace: Some("fast_space".into()),
        is_rls_enabled: Some(true),
        comment: None,
    });

    for (name, sql_type, not_null, default, generated, collate) in [
        ("id", "int4", true, None, None, None),
        ("email", "text", true, None, None, None),
        ("tenant_id", "int4", true, None, None, None),
        ("score", "int4", true, None, None, None),
        ("created_at", "timestamp", true, Some("now()"), None, None),
        (
            "email_len",
            "int4",
            true,
            None,
            Some(Generated {
                expression: "length(email)".into(),
                gen_type: GeneratedType::Stored,
            }),
            None,
        ),
        ("display_name", "text", false, None, None, Some("C")),
    ] {
        ddl.columns.push(Column {
            schema: "public".into(),
            table: "accounts".into(),
            name: name.into(),
            sql_type: sql_type.into(),
            type_schema: None,
            not_null,
            default: default.map(Into::into),
            generated,
            identity: None,
            dimensions: None,
            comment: None,
            collate: collate.map(Into::into),
            ordinal_position: None,
        });
    }

    ddl.pks.push(PrimaryKey::from_strings(
        "public".to_string(),
        "accounts".to_string(),
        "accounts_pkey".to_string(),
        vec!["id".to_string()],
    ));
    ddl.uniques.push(
        UniqueConstraint::from_strings(
            "public".to_string(),
            "accounts".to_string(),
            "accounts_email_tenant_id_key".to_string(),
            vec!["email".to_string(), "tenant_id".to_string()],
        )
        .initially_deferred(),
    );
    ddl.checks.push(CheckConstraint::new(
        "public",
        "accounts",
        "accounts_score_check",
        "score >= 0",
    ));
    ddl.checks.push(CheckConstraint::new(
        "public",
        "accounts",
        "accounts_score_tenant_check",
        "score >= 0 AND tenant_id > 0",
    ));
    ddl.policies.push(Policy {
        schema: "public".into(),
        table: "accounts".into(),
        name: "accounts_select_policy".into(),
        as_clause: Some("PERMISSIVE".into()),
        for_clause: Some("SELECT".into()),
        to: Some(vec!["app_user".into()]),
        using: Some("tenant_id = current_setting('app.tenant_id')::int".into()),
        with_check: None,
    });
    ddl.indexes.push(Index {
        schema: "public".into(),
        table: "accounts".into(),
        name: "accounts_email_active_idx".into(),
        name_explicit: false,
        columns: vec![IndexColumn::new("email")],
        is_unique: true,
        where_clause: Some("deleted_at IS NULL".into()),
        method: Some("hash".into()),
        with: None,
        concurrently: true,
    });

    ddl.indexes.push(Index {
        schema: "public".into(),
        table: "accounts".into(),
        name: "accounts_email_lower_idx".into(),
        name_explicit: true,
        columns: vec![
            IndexColumn::expression(r#"lower(("email")::text)"#).nulls_first(),
            IndexColumn::new("score").desc().nulls_last(),
        ],
        is_unique: false,
        where_clause: None,
        method: None,
        with: None,
        concurrently: false,
    });

    let generated = generate_rust_schema(
        &ddl,
        &CodegenOptions {
            include_schema: true,
            schema_name: "AppSchema".to_string(),
            ..Default::default()
        },
    );

    // An expression's quotes are escaped in the generated string literal.
    assert!(
        generated
            .code
            .contains(r#"struct AccountsEmailLowerIdx(#[index(expr = "lower((\"email\")::text)", nulls_first)] Accounts::email, #[index(desc, nulls_last)] Accounts::score);"#),
        "{}",
        generated.code
    );
    assert!(generated.code.contains("unlogged"));
    assert!(generated.code.contains("tablespace = \"fast_space\""));
    assert!(generated.code.contains("rls"));
    assert!(
        generated
            .code
            .contains("unique(columns(email, tenant_id), deferrable, initially_deferred)")
    );
    assert!(
        generated.code.contains("check = \"score >= 0\""),
        "single-column default-named check should be column-level"
    );
    assert!(generated.code.contains(
        "check(name = \"accounts_score_tenant_check\", expr = \"score >= 0 AND tenant_id > 0\")"
    ));
    assert!(generated.code.contains("default = now()"));
    assert!(
        generated
            .code
            .contains("generated(stored, \"length(email)\")")
    );
    assert!(generated.code.contains("collate = \"C\""));
    assert!(generated.code.contains(
        "#[PostgresIndex(unique, concurrent, method = \"hash\", where = \"deleted_at IS NULL\")]"
    ));
    assert!(generated.code.contains(
        "#[PostgresPolicy(as = \"PERMISSIVE\", for = \"SELECT\", to(\"app_user\"), using = \"tenant_id = current_setting('app.tenant_id')::int\")]"
    ));
    assert!(
        generated
            .code
            .contains("accounts_select_policy: AccountsSelectPolicy")
    );
}

#[test]
fn test_postgres_default_named_constraints_diff_clean() {
    let mut pulled = PostgresDDL::new();
    let mut generated = PostgresDDL::new();

    for ddl in [&mut pulled, &mut generated] {
        ddl.tables.push(Table::new("public", "users"));
        ddl.tables.push(Table::new("public", "posts"));
        ddl.columns
            .push(Column::new("public", "users", "id", "int4").not_null());
        ddl.columns
            .push(Column::new("public", "users", "email", "text").not_null());
        ddl.columns
            .push(Column::new("public", "posts", "id", "int4").not_null());
        ddl.columns
            .push(Column::new("public", "posts", "author_id", "int4").not_null());
        ddl.pks.push(PrimaryKey::from_strings(
            "public".to_string(),
            "users".to_string(),
            "users_pkey".to_string(),
            vec!["id".to_string()],
        ));
        ddl.uniques.push(UniqueConstraint::from_strings(
            "public".to_string(),
            "users".to_string(),
            "users_email_key".to_string(),
            vec!["email".to_string()],
        ));
        ddl.fks.push(ForeignKey::from_strings(
            "public".to_string(),
            "posts".to_string(),
            "posts_author_id_fkey".to_string(),
            vec!["author_id".to_string()],
            "public".to_string(),
            "users".to_string(),
            vec!["id".to_string()],
        ));
    }

    assert!(
        diff_ddl(&pulled, &generated).is_empty(),
        "PG default-named pkey/key/fkey constraints should diff clean"
    );
}

#[test]
fn test_postgres_index_generation() {
    let ddl = create_test_ddl();
    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated code:\n{}", generated.code);

    let parsed = SchemaParser::parse(&generated.code);

    // Debug: print all indexes found
    let index_names = parsed.index_names();
    println!("Found indexes: {:?}", index_names);

    // The index name uses to_pascal_case on "idx_posts_title" which produces "IdxPostsTitle"
    let idx = parsed
        .index("IdxPostsTitle", Dialect::PostgreSQL)
        .expect("Should have IdxPostsTitle index");

    assert!(!idx.is_unique(), "Index should not be unique");
    assert_eq!(idx.columns.len(), 1);
    assert_eq!(idx.columns[0], "Posts::title");
}

#[test]
fn test_postgres_type_mapping() {
    // Integer types
    assert_eq!(sql_type_to_rust_type("int2", true), "i16");
    assert_eq!(sql_type_to_rust_type("int4", true), "i32");
    assert_eq!(sql_type_to_rust_type("int8", true), "i64");
    assert_eq!(sql_type_to_rust_type("serial", true), "i32");
    assert_eq!(sql_type_to_rust_type("bigserial", true), "i64");

    // Float types
    assert_eq!(sql_type_to_rust_type("float4", true), "f32");
    assert_eq!(sql_type_to_rust_type("float8", true), "f64");

    // Text types
    assert_eq!(sql_type_to_rust_type("text", true), "String");
    assert_eq!(sql_type_to_rust_type("varchar", true), "String");

    // Other types
    assert_eq!(sql_type_to_rust_type("bool", true), "bool");
    assert_eq!(sql_type_to_rust_type("bytea", true), "Vec<u8>");
    assert_eq!(sql_type_to_rust_type("uuid", true), "uuid::Uuid");
    assert_eq!(sql_type_to_rust_type("jsonb", true), "serde_json::Value");

    // Nullable
    assert_eq!(sql_type_to_rust_type("int4", false), "Option<i32>");
    assert_eq!(sql_type_to_rust_type("text", false), "Option<String>");
    assert_eq!(
        sql_type_to_rust_type_with_dimensions("int4", Some(1), true),
        "Vec<i32>"
    );
    assert_eq!(
        sql_type_to_rust_type_with_dimensions("text", Some(1), false),
        "Option<Vec<String>>"
    );
}

// =============================================================================
// Introspection Processing Tests
// =============================================================================

#[test]
fn test_process_tables() {
    let raw = vec![
        RawTableInfo {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: false,
            is_temporary: false,
            tablespace: None,
            is_rls_enabled: false,
            comment: None,
        },
        RawTableInfo {
            schema: "public".into(),
            name: "posts".into(),
            is_unlogged: false,
            is_temporary: false,
            tablespace: None,
            is_rls_enabled: true,
            comment: None,
        },
        // System table should be filtered
        RawTableInfo {
            schema: "pg_catalog".into(),
            name: "pg_class".into(),
            is_unlogged: false,
            is_temporary: false,
            tablespace: None,
            is_rls_enabled: false,
            comment: None,
        },
    ];

    let tables = process_tables(&raw);
    assert_eq!(tables.len(), 2);
    let mut table_names: Vec<&str> = tables.iter().map(|t| &*t.name).collect();
    table_names.sort();
    assert_eq!(
        table_names,
        vec!["posts", "users"],
        "Should have exactly posts and users (no pg_catalog)"
    );
}

#[test]
fn test_process_columns() {
    let raw = vec![
        RawColumnInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "id".into(),
            column_type: "int4".into(),
            type_schema: None,
            not_null: true,
            default_value: None,
            is_identity: true,
            identity_type: Some("ALWAYS".into()),
            is_generated: false,
            generated_expression: None,
            generated_stored: false,
            dimensions: None,
            comment: None,
            ordinal_position: 1,
        },
        RawColumnInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "name".into(),
            column_type: "text".into(),
            type_schema: None,
            not_null: true,
            default_value: Some("'Anonymous'::text".into()),
            is_identity: false,
            identity_type: None,
            is_generated: false,
            generated_expression: None,
            generated_stored: false,
            dimensions: None,
            comment: None,
            ordinal_position: 2,
        },
    ];

    let columns = process_columns(&raw);
    assert_eq!(columns.len(), 2);

    let id_col = columns.iter().find(|c| c.name == "id").unwrap();
    assert!(id_col.identity.is_some());
    assert!(id_col.not_null);

    let name_col = columns.iter().find(|c| c.name == "name").unwrap();
    assert_eq!(name_col.default, Some("'Anonymous'::text".into()));
}

#[test]
fn test_process_columns_arrays_and_comments() {
    let tables = process_tables(&[RawTableInfo {
        schema: "public".into(),
        name: "array_comments".into(),
        is_unlogged: false,
        is_temporary: false,
        tablespace: None,
        is_rls_enabled: false,
        comment: Some("Table docs".into()),
    }]);
    assert_eq!(tables[0].comment.as_deref(), Some("Table docs"));

    let raw = vec![
        RawColumnInfo {
            schema: "public".into(),
            table: "array_comments".into(),
            name: "numbers".into(),
            column_type: "_int4".into(),
            type_schema: None,
            not_null: true,
            default_value: None,
            is_identity: false,
            identity_type: None,
            is_generated: false,
            generated_expression: None,
            generated_stored: false,
            dimensions: Some(1),
            comment: Some("Numbers docs".into()),
            ordinal_position: 1,
        },
        RawColumnInfo {
            schema: "public".into(),
            table: "array_comments".into(),
            name: "tags".into(),
            column_type: "_text".into(),
            type_schema: None,
            not_null: false,
            default_value: None,
            is_identity: false,
            identity_type: None,
            is_generated: false,
            generated_expression: None,
            generated_stored: false,
            dimensions: Some(1),
            comment: Some("Tags docs".into()),
            ordinal_position: 2,
        },
    ];

    let columns = process_columns(&raw);
    let numbers = columns.iter().find(|c| c.name == "numbers").unwrap();
    assert_eq!(numbers.sql_type, "int4");
    assert_eq!(numbers.dimensions, Some(1));
    assert_eq!(numbers.comment.as_deref(), Some("Numbers docs"));

    let mut ddl = PostgresDDL::new();
    for table in tables {
        ddl.tables.push(table);
    }
    for column in columns {
        ddl.columns.push(column);
    }

    let generated = generate_rust_schema(&ddl, &CodegenOptions::default());
    let code = generated.code;
    assert!(code.contains("/// Table docs"));
    assert!(code.contains("/// Numbers docs"));
    assert!(code.contains("numbers: Vec<i32>,"));
    assert!(code.contains("/// Tags docs"));
    assert!(code.contains("tags: Option<Vec<String>>,"));

    let mut desired = PostgresDDL::new();
    desired
        .tables
        .push(Table::new("public", "array_comments").comment("Table docs"));
    let mut desired_numbers = Column::new("public", "array_comments", "numbers", "INTEGER");
    desired_numbers.not_null = true;
    desired_numbers.dimensions = Some(1);
    desired_numbers.comment = Some(Cow::Borrowed("Numbers docs"));
    desired.columns.push(desired_numbers);

    let mut desired_tags = Column::new("public", "array_comments", "tags", "TEXT");
    desired_tags.dimensions = Some(1);
    desired_tags.comment = Some(Cow::Borrowed("Tags docs"));
    desired.columns.push(desired_tags);

    let diffs = diff_ddl(&ddl, &desired);
    assert!(
        diffs.is_empty(),
        "expected introspected arrays/comments to diff cleanly: {diffs:?}"
    );
}

#[test]
fn test_process_columns_preserves_virtual_generated_kind() {
    let raw = vec![RawColumnInfo {
        schema: "public".into(),
        table: "users".into(),
        name: "name_len".into(),
        column_type: "int4".into(),
        type_schema: None,
        not_null: false,
        default_value: None,
        is_identity: false,
        identity_type: None,
        is_generated: true,
        generated_expression: Some("length(name)".into()),
        generated_stored: false,
        dimensions: None,
        comment: None,
        ordinal_position: 1,
    }];

    let columns = process_columns(&raw);
    let generated = columns[0].generated.as_ref().expect("generated column");
    assert_eq!(generated.gen_type, GeneratedType::Virtual);
    assert_eq!(generated.expression, "length(name)");
}

#[test]
fn test_process_indexes() {
    let raw = vec![
        RawIndexInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "idx_users_email".into(),
            is_unique: true,
            is_primary: false,
            method: "btree".into(),
            columns: vec![RawIndexColumnInfo {
                name: "email".into(),
                is_expression: false,
                asc: true,
                nulls_first: false,
                opclass: None,
            }],
            where_clause: None,
            concurrent: false,
        },
        // Primary key index should be filtered out
        RawIndexInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "users_pkey".into(),
            is_unique: true,
            is_primary: true,
            method: "btree".into(),
            columns: vec![RawIndexColumnInfo {
                name: "id".into(),
                is_expression: false,
                asc: true,
                nulls_first: false,
                opclass: None,
            }],
            where_clause: None,
            concurrent: false,
        },
    ];

    let indexes = process_indexes(&raw);
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0].name, "idx_users_email");
    assert!(indexes[0].is_unique);
}

#[test]
fn test_process_foreign_keys() {
    let raw = vec![RawForeignKeyInfo {
        schema: "public".into(),
        table: "posts".into(),
        name: "posts_author_id_fkey".into(),
        columns: vec!["author_id".into()],
        schema_to: "public".into(),
        table_to: "users".into(),
        columns_to: vec!["id".into()],
        on_update: "NO ACTION".into(),
        on_delete: "CASCADE".into(),
        deferrable: false,
        initially_deferred: false,
    }];

    static RAW_FKS: OnceLock<Vec<RawForeignKeyInfo>> = OnceLock::new();

    let fks = process_foreign_keys(RAW_FKS.get_or_init(|| raw));
    assert_eq!(fks.len(), 1);
    assert_eq!(fks[0].name, "posts_author_id_fkey");
    assert_eq!(fks[0].table_to, "users");
    assert_eq!(fks[0].on_delete, Some("CASCADE".into()));
}

#[test]
fn test_process_primary_keys() {
    let raw = vec![RawPrimaryKeyInfo {
        schema: "public".to_string(),
        table: "users".to_string(),
        name: "users_pkey".to_string(),
        columns: vec!["id".to_string()],
    }];

    let pks = process_primary_keys(&raw);
    assert_eq!(pks.len(), 1);
    assert_eq!(pks[0].name, "users_pkey");
    assert_eq!(pks[0].columns.len(), 1);
}

#[test]
fn test_process_unique_constraints() {
    let raw = vec![
        RawUniqueInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "users_email_key".into(),
            columns: vec!["email".into()],
            nulls_not_distinct: false,
            deferrable: false,
            initially_deferred: false,
        },
        RawUniqueInfo {
            schema: "public".into(),
            table: "users".into(),
            name: "users_username_domain_key".into(),
            columns: vec!["username".into(), "domain".into()],
            nulls_not_distinct: true,
            deferrable: false,
            initially_deferred: false,
        },
    ];

    let uniques = process_unique_constraints(&raw);
    assert_eq!(uniques.len(), 2);

    let email_unique = uniques
        .iter()
        .find(|u| u.name == "users_email_key")
        .unwrap();
    assert_eq!(email_unique.columns.len(), 1);
    assert!(!email_unique.nulls_not_distinct);

    let composite = uniques
        .iter()
        .find(|u| u.name == "users_username_domain_key")
        .unwrap();
    assert_eq!(composite.columns.len(), 2);
    assert!(composite.nulls_not_distinct);
}

// =============================================================================
// Enum Tests
// =============================================================================

#[test]
fn test_process_enums() {
    use drizzle_migrations::postgres::introspect::{RawEnumInfo, process_enums};

    let raw = vec![
        RawEnumInfo {
            schema: "public".into(),
            name: "status".into(),
            values: vec!["pending".into(), "active".into(), "completed".into()],
        },
        RawEnumInfo {
            schema: "public".into(),
            name: "priority".into(),
            values: vec!["low".into(), "medium".into(), "high".into()],
        },
        // System schema should be filtered
        RawEnumInfo {
            schema: "pg_catalog".into(),
            name: "anyenum".into(),
            values: vec![],
        },
    ];

    let enums = process_enums(&raw);
    assert_eq!(enums.len(), 2);

    let status = enums.iter().find(|e| e.name == "status").unwrap();
    assert_eq!(status.schema, "public");
    assert_eq!(status.values.len(), 3);
    assert_eq!(status.values[0], "pending");

    let priority = enums.iter().find(|e| e.name == "priority").unwrap();
    assert_eq!(priority.values.len(), 3);
}

// =============================================================================
// Complex Type Tests
// =============================================================================

#[test]
fn test_postgres_array_type_mapping() {
    // PostgreSQL array types use _ prefix (udt_name). We map these to Vec<T>.
    assert_eq!(sql_type_to_rust_type("_int4", true), "Vec<i32>");
    assert_eq!(sql_type_to_rust_type("_text", true), "Vec<String>");
}

#[test]
fn test_postgres_date_time_types() {
    assert_eq!(sql_type_to_rust_type("date", true), "chrono::NaiveDate");
    assert_eq!(sql_type_to_rust_type("time", true), "chrono::NaiveTime");
    assert_eq!(
        sql_type_to_rust_type("timestamp", true),
        "chrono::NaiveDateTime"
    );
    assert_eq!(
        sql_type_to_rust_type("timestamptz", true),
        "chrono::DateTime<chrono::Utc>"
    );
}

#[test]
fn test_postgres_json_types() {
    assert_eq!(sql_type_to_rust_type("json", true), "serde_json::Value");
    assert_eq!(sql_type_to_rust_type("jsonb", true), "serde_json::Value");
}

#[test]
fn test_postgres_numeric_types() {
    // Small integers
    assert_eq!(sql_type_to_rust_type("int2", true), "i16");
    assert_eq!(sql_type_to_rust_type("smallint", true), "i16");
    assert_eq!(sql_type_to_rust_type("smallserial", true), "i16");

    // Regular integers
    assert_eq!(sql_type_to_rust_type("int4", true), "i32");
    assert_eq!(sql_type_to_rust_type("integer", true), "i32");
    assert_eq!(sql_type_to_rust_type("serial", true), "i32");

    // Big integers
    assert_eq!(sql_type_to_rust_type("int8", true), "i64");
    assert_eq!(sql_type_to_rust_type("bigint", true), "i64");
    assert_eq!(sql_type_to_rust_type("bigserial", true), "i64");

    // Floating point
    assert_eq!(sql_type_to_rust_type("float4", true), "f32");
    assert_eq!(sql_type_to_rust_type("real", true), "f32");
    assert_eq!(sql_type_to_rust_type("float8", true), "f64");

    // Exact numbers.
    for sql_type in ["numeric", "decimal", "numeric(10,2)"] {
        assert_eq!(
            sql_type_to_rust_type(sql_type, true),
            "rust_decimal::Decimal"
        );
    }
}

#[test]
fn test_postgres_text_types() {
    assert_eq!(sql_type_to_rust_type("text", true), "String");
    assert_eq!(sql_type_to_rust_type("varchar", true), "String");
    assert_eq!(sql_type_to_rust_type("char", true), "String");
    assert_eq!(sql_type_to_rust_type("bpchar", true), "String");
    assert_eq!(sql_type_to_rust_type("name", true), "String");
}

#[test]
fn test_postgres_binary_types() {
    assert_eq!(sql_type_to_rust_type("bytea", true), "Vec<u8>");
}

#[test]
fn test_postgres_uuid_type() {
    assert_eq!(sql_type_to_rust_type("uuid", true), "uuid::Uuid");
    assert_eq!(sql_type_to_rust_type("uuid", false), "Option<uuid::Uuid>");
}

// =============================================================================
// Check Constraint Tests
// =============================================================================

#[test]
fn test_process_check_constraints() {
    use drizzle_migrations::postgres::introspect::{RawCheckInfo, process_check_constraints};

    let raw = vec![
        RawCheckInfo {
            schema: "public".into(),
            table: "products".into(),
            name: "products_price_check".into(),
            expression: "price > 0".into(),
        },
        RawCheckInfo {
            schema: "public".into(),
            table: "products".into(),
            name: "products_quantity_check".into(),
            expression: "quantity >= 0".into(),
        },
    ];

    let checks = process_check_constraints(&raw);
    assert_eq!(checks.len(), 2);

    let price_check = checks
        .iter()
        .find(|c| c.name == "products_price_check")
        .unwrap();
    assert_eq!(price_check.value, "price > 0");
    assert_eq!(price_check.table, "products");
}

// =============================================================================
// Generated Column Tests
// =============================================================================

#[test]
fn test_generated_column_codegen() {
    use drizzle_migrations::postgres::ddl::Generated;

    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "products".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "products".into(),
        name: "price".into(),
        sql_type: "numeric".into(),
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

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "products".into(),
        name: "quantity".into(),
        sql_type: "int4".into(),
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

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "products".into(),
        name: "total".into(),
        sql_type: "numeric".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: Some(Generated {
            expression: "price * quantity".into(),
            gen_type: GeneratedType::Stored,
        }),
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);
    let parsed = SchemaParser::parse(&generated.code);

    // Verify table exists
    let table = parsed
        .table("Products", Dialect::PostgreSQL)
        .expect("Should have Products table");

    // Regular columns should be present without generated attribute
    let price = table.field("price").expect("Should have price field");
    assert!(
        !price.has_attr("generated"),
        "price should NOT have generated attribute"
    );

    let quantity = table.field("quantity").expect("Should have quantity field");
    assert!(
        !quantity.has_attr("generated"),
        "quantity should NOT have generated attribute"
    );

    // Generated column should have the generated(stored, "...") attribute
    let total = table.field("total").expect("Should have total field");
    assert!(
        total.attrs.iter().any(|a| a.contains("generated(stored")),
        "total should have generated(stored, ...) attribute, got: {:?}",
        total.attrs
    );
}

#[test]
fn test_table_storage_attrs_codegen() {
    let mut ddl = PostgresDDL::new();

    let mut table = Table::new("public", "audit_log").unlogged();
    table.tablespace = Some("fast_storage".into());
    table.is_rls_enabled = Some(true);
    ddl.tables.push(table);
    ddl.columns
        .push(Column::new("public", "audit_log", "id", "int4").not_null());

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    assert!(
        generated
            .code
            .contains("#[PostgresTable(unlogged, tablespace = \"fast_storage\", rls)]"),
        "expected storage attrs in generated code:\n{}",
        generated.code
    );
}

// =============================================================================
// Default Value Tests
// =============================================================================

#[test]
fn test_default_value_codegen() {
    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "settings".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "settings".into(),
        name: "enabled".into(),
        sql_type: "bool".into(),
        type_schema: None,
        not_null: true,
        default: Some("true".into()),
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "settings".into(),
        name: "retries".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: Some("3".into()),
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "settings".into(),
        name: "name".into(),
        sql_type: "text".into(),
        type_schema: None,
        not_null: true,
        default: Some("'default'::text".into()),
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);
    let parsed = SchemaParser::parse(&generated.code);

    let settings = parsed
        .table("Settings", Dialect::PostgreSQL)
        .expect("Should have Settings");

    // Check boolean default
    let enabled = settings.field("enabled").unwrap();
    assert_eq!(enabled.default_value(), Some("true".into()));

    // Check numeric default
    let retries = settings.field("retries").unwrap();
    assert_eq!(retries.default_value(), Some("3".into()));

    // Check string default (should be quoted)
    let name = settings.field("name").unwrap();
    assert_eq!(name.default_value(), Some("\"default\"".into()));
}

#[test]
fn test_cast_and_unsupported_default_codegen() {
    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "events".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    let column = |name: &'static str, sql_type: &'static str, default: &'static str| Column {
        schema: "public".into(),
        table: "events".into(),
        name: name.into(),
        sql_type: sql_type.into(),
        type_schema: None,
        not_null: true,
        default: Some(default.into()),
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    };

    // Multi-word cast types are stripped from literal defaults.
    ddl.columns.push(column(
        "starts_at",
        "timestamp",
        "'2020-01-01 00:00:00'::timestamp without time zone",
    ));
    ddl.columns.push(column(
        "ends_at",
        "timestamptz",
        "'2020-01-01 00:00:00+00'::timestamp(3) with time zone",
    ));
    ddl.columns.push(column(
        "window",
        "interval",
        "'1 year'::interval year to month",
    ));
    // Expression defaults keep their structure.
    ddl.columns.push(column(
        "expires_at",
        "timestamptz",
        "(now() + '1 day'::interval)",
    ));
    // Untranslatable defaults are skipped with a comment instead of raw SQL.
    ddl.columns.push(column("tags", "text", "ARRAY[]::text[]"));

    let generated = generate_rust_schema(&ddl, &CodegenOptions::default());
    // A raw SQL fallback would make the generated module unparseable.
    let parsed = SchemaParser::parse(&generated.code);
    let events = parsed
        .table("Events", Dialect::PostgreSQL)
        .expect("Should have Events");

    assert_eq!(
        events.field("starts_at").unwrap().default_value(),
        Some("\"2020-01-01 00:00:00\"".into())
    );
    assert_eq!(
        events.field("ends_at").unwrap().default_value(),
        Some("\"2020-01-01 00:00:00+00\"".into())
    );
    assert_eq!(
        events.field("window").unwrap().default_value(),
        Some("\"1 year\"".into())
    );
    assert_eq!(
        events.field("expires_at").unwrap().default_value(),
        Some("(now() + \"1 day\")".into())
    );
    assert_eq!(events.field("tags").unwrap().default_value(), None);
    assert!(
        generated
            .code
            .contains("// TODO: default `ARRAY[]::text[]` cannot be expressed"),
        "unsupported default should be flagged in the generated code:\n{}",
        generated.code
    );
}

// =============================================================================
// Identity Column Tests
// =============================================================================

#[test]
fn test_identity_column_types() {
    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "test_identity".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    // Identity ALWAYS
    ddl.columns.push(Column {
        schema: "public".into(),
        table: "test_identity".into(),
        name: "id_always".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(Identity {
            name: "id_always_seq".into(),
            schema: Some("public".into()),
            type_: IdentityType::Always,
            increment: None,
            min_value: None,
            max_value: None,
            start_with: None,
            cache: None,
            cycle: None,
        }),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    // Identity BY DEFAULT
    ddl.columns.push(Column {
        schema: "public".into(),
        table: "test_identity".into(),
        name: "id_by_default".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(Identity {
            name: "id_by_default_seq".into(),
            schema: Some("public".into()),
            type_: IdentityType::ByDefault,
            increment: None,
            min_value: None,
            max_value: None,
            start_with: None,
            cache: None,
            cycle: None,
        }),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.pks.push(
        PrimaryKey::from_strings(
            "public".to_string(),
            "test_identity".to_string(),
            "test_identity_pkey".to_string(),
            vec!["id_always".to_string()],
        )
        .explicit_name(),
    );

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);
    let parsed = SchemaParser::parse(&generated.code);

    let table = parsed
        .table("TestIdentity", Dialect::PostgreSQL)
        .expect("Should have TestIdentity");

    // ALWAYS should generate identity(always)
    let id_always = table.field("id_always").unwrap();
    assert!(
        id_always.has_attr("identity(always)"),
        "Should have identity(always) attribute"
    );

    // BY DEFAULT should generate just identity
    let id_by_default = table.field("id_by_default").unwrap();
    assert!(
        id_by_default.has_attr("identity"),
        "Should have identity attribute"
    );
    assert!(
        !id_by_default.has_attr("identity(always)"),
        "Should NOT have identity(always)"
    );
}

// =============================================================================
// Unique Index Tests
// =============================================================================

#[test]
fn test_unique_index_generation() {
    let mut ddl = PostgresDDL::new();

    ddl.tables.push(Table {
        schema: "public".into(),
        name: "items".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "items".into(),
        name: "code".into(),
        sql_type: "text".into(),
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

    // Unique index
    ddl.indexes.push(Index {
        schema: "public".into(),
        table: "items".into(),
        name: "idx_items_code_unique".into(),
        columns: vec![IndexColumn::new("code")],
        is_unique: true,
        name_explicit: true,
        where_clause: None,
        with: None,
        method: Some("btree".into()),
        concurrently: false,
    });

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);
    let parsed = SchemaParser::parse(&generated.code);

    let idx = parsed
        .index("IdxItemsCodeUnique", Dialect::PostgreSQL)
        .expect("Should have unique index");
    assert!(idx.is_unique(), "Index should be unique");
    assert!(
        idx.attr.contains("unique"),
        "Index attr should contain unique"
    );
}

// =============================================================================
// Sequence Tests
// =============================================================================

#[test]
fn test_process_sequences() {
    use drizzle_migrations::postgres::introspect::{RawSequenceInfo, process_sequences};

    let raw = vec![
        // Serial-owned per pg_depend: must not surface as an entity.
        RawSequenceInfo {
            schema: "public".into(),
            name: "users_id_seq".into(),
            data_type: Some("bigint".into()),
            start_value: Some("1".into()),
            min_value: Some("1".into()),
            max_value: Some("9223372036854775807".into()),
            increment: Some("1".into()),
            cycle: Some(false),
            cache_value: Some("1".into()),
            owned_by: Some("public.users".into()),
        },
        RawSequenceInfo {
            schema: "public".into(),
            name: "order_num_seq".into(),
            data_type: Some("integer".into()),
            start_value: Some("1000".into()),
            min_value: Some("1000".into()),
            max_value: Some("2147483647".into()),
            increment: Some("1".into()),
            cycle: Some(true),
            cache_value: Some("10".into()),
            owned_by: None,
        },
        // Hand-managed but serial-shaped name: ownership (not the name
        // pattern) decides, so this one must be kept.
        RawSequenceInfo {
            schema: "public".into(),
            name: "invoices_number_seq".into(),
            data_type: Some("bigint".into()),
            start_value: Some("1".into()),
            min_value: Some("1".into()),
            max_value: Some("9223372036854775807".into()),
            increment: Some("1".into()),
            cycle: Some(false),
            cache_value: Some("1".into()),
            owned_by: None,
        },
    ];

    let sequences = process_sequences(&raw);
    assert_eq!(
        sequences.len(),
        2,
        "owned sequence must be dropped, standalone ones kept"
    );
    assert!(!sequences.iter().any(|s| s.name == "users_id_seq"));
    assert!(sequences.iter().any(|s| s.name == "invoices_number_seq"));

    let order_seq = sequences
        .iter()
        .find(|s| s.name == "order_num_seq")
        .unwrap();
    assert_eq!(order_seq.start_with, Some("1000".into()));
    assert_eq!(order_seq.cycle, Some(true));
    assert_eq!(order_seq.cache_size, Some(10));
}

// =============================================================================
// Schema Generation Tests
// =============================================================================

#[test]
fn test_schema_struct_generation() {
    let ddl = create_test_ddl();
    let options = CodegenOptions {
        include_schema: true,
        schema_name: "AppSchema".into(),
        use_pub: true,
        ..Default::default()
    };

    let generated = generate_rust_schema(&ddl, &options);
    let parsed = SchemaParser::parse(&generated.code);

    let schema = parsed.schema.expect("Should have schema");
    assert_eq!(schema.name, "AppSchema");
    assert_eq!(schema.dialect, Dialect::PostgreSQL);

    // Should have members for tables
    assert!(schema.members.contains_key("users"));
    assert!(schema.members.contains_key("posts"));
}

// =============================================================================
// Role Tests
// =============================================================================

#[test]
fn test_process_roles() {
    use drizzle_migrations::postgres::introspect::{RawRoleInfo, process_roles};

    let role = |name: &str, admin: bool, conn_limit: i32| RawRoleInfo {
        name: name.into(),
        superuser: admin,
        create_db: admin,
        create_role: admin,
        inherit: true,
        can_login: true,
        replication: admin,
        bypass_rls: admin,
        conn_limit,
    };
    let raw = [
        role("app_user", false, 5),
        role("admin", true, -1),
        // A system role is left out.
        role("postgres", true, -1),
    ];

    let roles = process_roles(&raw);
    assert_eq!(roles.len(), 2);

    let app_user = roles.iter().find(|r| r.name == "app_user").unwrap();
    assert_eq!(app_user.create_db, Some(false));
    assert_eq!(app_user.inherit, Some(true));
    assert_eq!(app_user.can_login, Some(true));
    assert_eq!(app_user.superuser, Some(false));
    assert_eq!(app_user.conn_limit, Some(5));

    let admin = roles.iter().find(|r| r.name == "admin").unwrap();
    assert_eq!(admin.create_role, Some(true));
    assert_eq!(admin.replication, Some(true));
    assert_eq!(admin.conn_limit, None);
}

// =============================================================================
// Enum Codegen Tests
// =============================================================================

#[test]
fn test_enum_codegen() {
    let mut ddl = PostgresDDL::new();

    // Add an enum type
    ddl.enums.push(Enum::from_strings(
        "public".to_string(),
        "order_status".to_string(),
        vec![
            "pending".to_string(),
            "processing".to_string(),
            "completed".to_string(),
            "cancelled".to_string(),
        ],
    ));

    // Add a table that uses the enum
    ddl.tables.push(Table {
        schema: "public".into(),
        name: "orders".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "orders".into(),
        name: "id".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(identity_always()),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "orders".into(),
        name: "status".into(),
        sql_type: "order_status".into(), // References the enum
        type_schema: Some("public".into()),
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "orders".into(),
        name: "previous_status".into(),
        sql_type: "order_status".into(), // References the enum, nullable
        type_schema: Some("public".into()),
        not_null: false,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.pks.push(
        PrimaryKey::from_strings(
            "public".to_string(),
            "orders".to_string(),
            "orders_pkey".to_string(),
            vec!["id".to_string()],
        )
        .explicit_name(),
    );

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated code with enum:\n{}", generated.code);

    // Verify enum was generated
    assert_eq!(
        generated.enums,
        vec!["order_status".to_string()],
        "Should have exactly one enum: order_status"
    );

    // #[derive(PostgresEnum)] stores the Rust names as the SQL type and
    // values, so they keep the database spelling.
    let expected_enum = concat!(
        "#[allow(non_camel_case_types)]\n",
        "#[derive(PostgresEnum, Clone, Copy, Debug, Default, PartialEq)]\n",
        "enum order_status {\n",
        "    #[default]\n",
        "    pending,\n",
        "    processing,\n",
        "    completed,\n",
        "    cancelled,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_enum),
        "Should have exact enum definition"
    );

    // Verify table uses the enum type with correct column attributes
    let parsed = SchemaParser::parse(&generated.code);
    let orders = parsed
        .table("Orders", Dialect::PostgreSQL)
        .expect("Should have Orders table");

    let status = orders.field("status").expect("Should have status field");
    assert_eq!(
        status.ty, "order_status",
        "status should be order_status type"
    );
    assert!(status.has_attr("enum"), "status should have enum attribute");

    let prev_status = orders
        .field("previous_status")
        .expect("Should have previous_status field");
    assert_eq!(
        prev_status.ty, "Option<order_status>",
        "previous_status should be Option<order_status>"
    );
    assert!(
        prev_status.has_attr("enum"),
        "previous_status should have enum attribute"
    );
}

#[test]
fn test_multiple_enums_codegen() {
    let mut ddl = PostgresDDL::new();

    // Add multiple enum types
    ddl.enums.push(Enum::from_strings(
        "public".to_string(),
        "priority".to_string(),
        vec!["low".to_string(), "medium".to_string(), "high".to_string()],
    ));

    ddl.enums.push(Enum::from_strings(
        "public".to_string(),
        "task_type".to_string(),
        vec![
            "bug".to_string(),
            "feature".to_string(),
            "chore".to_string(),
        ],
    ));

    // Add a table that uses both enums
    ddl.tables.push(Table {
        schema: "public".into(),
        name: "tasks".into(),
        is_unlogged: None,
        is_temporary: None,
        inherits: None,
        tablespace: None,
        is_rls_enabled: Some(false),
        comment: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "tasks".into(),
        name: "id".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: Some(identity_always()),
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "tasks".into(),
        name: "priority".into(),
        sql_type: "priority".into(),
        type_schema: Some("public".into()),
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "tasks".into(),
        name: "task_type".into(),
        sql_type: "task_type".into(),
        type_schema: Some("public".into()),
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: None,
    });

    ddl.pks.push(
        PrimaryKey::from_strings(
            "public".to_string(),
            "tasks".to_string(),
            "tasks_pkey".to_string(),
            vec!["id".to_string()],
        )
        .explicit_name(),
    );

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated code with multiple enums:\n{}", generated.code);

    // Both enums should be generated
    let mut enums = generated.enums.clone();
    enums.sort();
    assert_eq!(
        enums,
        vec!["priority", "task_type"],
        "Should have exactly priority and task_type enums"
    );

    // Verify exact enum definitions
    let expected_priority = concat!(
        "#[allow(non_camel_case_types)]\n",
        "#[derive(PostgresEnum, Clone, Copy, Debug, Default, PartialEq)]\n",
        "enum priority {\n",
        "    #[default]\n",
        "    low,\n",
        "    medium,\n",
        "    high,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_priority),
        "Should have exact Priority enum definition"
    );

    let expected_task_type = concat!(
        "#[allow(non_camel_case_types)]\n",
        "#[derive(PostgresEnum, Clone, Copy, Debug, Default, PartialEq)]\n",
        "enum task_type {\n",
        "    #[default]\n",
        "    bug,\n",
        "    feature,\n",
        "    chore,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_task_type),
        "Should have exact TaskType enum definition"
    );

    // Verify table uses both enum types
    let parsed = SchemaParser::parse(&generated.code);
    let tasks = parsed
        .table("Tasks", Dialect::PostgreSQL)
        .expect("Should have Tasks table");

    let priority = tasks.field("priority").expect("Should have priority field");
    assert_eq!(priority.ty, "priority", "priority should be priority type");
    assert!(
        priority.has_attr("enum"),
        "priority should have enum attribute"
    );

    let task_type = tasks
        .field("task_type")
        .expect("Should have task_type field");
    assert_eq!(
        task_type.ty, "task_type",
        "task_type should be task_type type"
    );
    assert!(
        task_type.has_attr("enum"),
        "task_type should have enum attribute"
    );
}

#[test]
fn test_enum_with_special_values() {
    let mut ddl = PostgresDDL::new();

    // Add an enum with values that need pascal case conversion
    ddl.enums.push(Enum::from_strings(
        "public".to_string(),
        "http_method".to_string(),
        vec![
            "GET".to_string(),
            "POST".to_string(),
            "PUT".to_string(),
            "DELETE".to_string(),
            "PATCH".to_string(),
        ],
    ));

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated enum with special values:\n{}", generated.code);

    // Values that are Rust identifiers keep their spelling: the variant
    // name is the stored value.
    let expected_enum = concat!(
        "#[allow(non_camel_case_types)]\n",
        "#[derive(PostgresEnum, Clone, Copy, Debug, Default, PartialEq)]\n",
        "enum http_method {\n",
        "    #[default]\n",
        "    GET,\n",
        "    POST,\n",
        "    PUT,\n",
        "    DELETE,\n",
        "    PATCH,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_enum),
        "Should have exact http_method enum definition:\n{}",
        generated.code
    );
    assert!(generated.warnings.is_empty(), "{:?}", generated.warnings);

    // Values that are not identifiers fall back to PascalCase variants,
    // with a warning that the stored values change.
    let mut ddl = PostgresDDL::new();
    ddl.enums.push(Enum::from_strings(
        "public".to_string(),
        "mood".to_string(),
        vec!["very happy".to_string(), "sad".to_string()],
    ));
    let generated = generate_rust_schema(&ddl, &CodegenOptions::default());
    assert!(
        generated
            .code
            .contains("enum mood {\n    #[default]\n    VeryHappy,\n    Sad,\n}"),
        "{}",
        generated.code
    );
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.contains("'very happy'")),
        "{:?}",
        generated.warnings
    );
}

// =============================================================================
// Materialized View Tests
// =============================================================================

#[test]
fn test_materialized_view_codegen() {
    use drizzle_migrations::postgres::ddl::View;

    let mut ddl = PostgresDDL::new();

    // Add a regular view
    ddl.views.push(View {
        schema: "public".into(),
        name: "active_users".into(),
        definition: Some("SELECT * FROM users WHERE active = true".into()),
        materialized: false,
        with: None,
        is_existing: false,
        with_no_data: None,
        using: None,
        tablespace: None,
    });

    // Add columns for the view
    ddl.columns.push(Column {
        schema: "public".into(),
        table: "active_users".into(),
        name: "id".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(1),
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "active_users".into(),
        name: "name".into(),
        sql_type: "text".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(2),
    });

    // Add a materialized view
    ddl.views.push(View {
        schema: "analytics".into(),
        name: "monthly_sales".into(),
        definition: Some("SELECT * FROM sales WHERE date > now() - interval '30 days'".into()),
        materialized: true,
        with: None,
        is_existing: false,
        with_no_data: None,
        using: None,
        tablespace: None,
    });

    // Add columns for the materialized view
    ddl.columns.push(Column {
        schema: "analytics".into(),
        table: "monthly_sales".into(),
        name: "id".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(1),
    });

    ddl.columns.push(Column {
        schema: "analytics".into(),
        table: "monthly_sales".into(),
        name: "amount".into(),
        sql_type: "numeric".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(2),
    });

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!("Generated code with views:\n{}", generated.code);

    // Verify views list
    let mut views = generated.views.clone();
    views.sort();
    assert_eq!(
        views,
        vec!["active_users", "monthly_sales"],
        "Should have exactly active_users and monthly_sales views"
    );

    // Verify exact regular view struct
    let expected_active = concat!(
        "#[PostgresView(definition = \"SELECT * FROM users WHERE active = true\")]\n",
        "struct ActiveUsers {\n",
        "    id: i32,\n",
        "    name: String,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_active),
        "Should have exact ActiveUsers view definition"
    );

    // Verify exact materialized view struct with schema attribute
    let expected_monthly = concat!(
        "#[PostgresView(schema = \"analytics\", materialized, definition = \"SELECT * FROM sales WHERE date > now() - interval '30 days'\")]\n",
        "struct MonthlySales {\n",
        "    id: i32,\n",
        "    amount: rust_decimal::Decimal,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_monthly),
        "Should have exact MonthlySales materialized view with schema attribute"
    );
}

#[test]
fn test_materialized_view_with_options_codegen() {
    use drizzle_migrations::postgres::ddl::View;

    let mut ddl = PostgresDDL::new();

    // Add a materialized view with all options
    ddl.views.push(View {
        schema: "public".into(),
        name: "user_stats".into(),
        definition: Some("SELECT user_id, count(*) as count FROM events GROUP BY user_id".into()),
        materialized: true,
        with: None,
        is_existing: false,
        with_no_data: Some(true),
        using: Some("heap".into()),
        tablespace: Some("fast_ssd".into()),
    });

    // Add columns for the view
    ddl.columns.push(Column {
        schema: "public".into(),
        table: "user_stats".into(),
        name: "user_id".into(),
        sql_type: "int4".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(1),
    });

    ddl.columns.push(Column {
        schema: "public".into(),
        table: "user_stats".into(),
        name: "count".into(),
        sql_type: "int8".into(),
        type_schema: None,
        not_null: true,
        default: None,
        generated: None,
        identity: None,
        dimensions: None,
        comment: None,
        collate: None,
        ordinal_position: Some(2),
    });

    let options = CodegenOptions::default();
    let generated = generate_rust_schema(&ddl, &options);

    println!(
        "Generated code with materialized view options:\n{}",
        generated.code
    );

    // Verify views list
    assert_eq!(
        generated.views,
        vec!["user_stats".to_string()],
        "Should have exactly user_stats view"
    );

    // Verify exact materialized view struct with all options
    let expected_view = concat!(
        "#[PostgresView(materialized, with_no_data, using = \"heap\", tablespace = \"fast_ssd\", ",
        "definition = \"SELECT user_id, count(*) as count FROM events GROUP BY user_id\")]\n",
        "struct UserStats {\n",
        "    user_id: i32,\n",
        "    count: i64,\n",
        "}",
    );
    assert!(
        generated.code.contains(expected_view),
        "Should have exact UserStats materialized view with all options"
    );
}
