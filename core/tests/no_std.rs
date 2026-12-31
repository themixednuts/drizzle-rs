//! Test that drizzle-core compiles and works in no_std environments
//!
//! Run with: cargo test -p drizzle-core --no-default-features --features "alloc,sqlite"

#![no_std]

extern crate alloc;

use drizzle_core::{SQL, SQLParam, TableRef, Token};

// Define a mock value type for testing
#[derive(Clone, Debug)]
pub struct TestValue;

impl SQLParam for TestValue {
    const DIALECT: drizzle_core::dialect::Dialect = drizzle_core::dialect::Dialect::SQLite;
    type DialectMarker = drizzle_core::dialect::SQLiteDialect;
}

#[derive(Clone, Debug)]
pub struct PostgresTestValue;

impl SQLParam for PostgresTestValue {
    const DIALECT: drizzle_core::dialect::Dialect = drizzle_core::dialect::Dialect::PostgreSQL;
    type DialectMarker = drizzle_core::dialect::PostgresDialect;
}

#[derive(Clone, Debug)]
pub struct MySQLTestValue;

impl SQLParam for MySQLTestValue {
    const DIALECT: drizzle_core::dialect::Dialect = drizzle_core::dialect::Dialect::MySQL;
    type DialectMarker = drizzle_core::dialect::MySQLDialect;
}

#[test]
fn test_sql_empty_no_std() {
    let sql: SQL<'_, TestValue> = SQL::empty();
    assert!(sql.chunks.is_empty());
}

#[test]
fn test_sql_raw_no_std() {
    let sql: SQL<'_, TestValue> = SQL::raw("SELECT * FROM users");
    let result = sql.sql();
    assert_eq!(result, "SELECT * FROM users");
}

#[test]
fn test_sql_raw_cow_no_std() {
    let sql: SQL<'_, TestValue> = SQL::raw("SELECT 1");
    let result = sql.sql();
    assert_eq!(result, "SELECT 1");
}

#[test]
fn test_sql_ident_no_std() {
    let sql: SQL<'_, TestValue> = SQL::ident("users");
    let result = sql.sql();
    assert_eq!(result, "\"users\"");
}

#[test]
fn test_sql_push_token_no_std() {
    let sql: SQL<'_, TestValue> = SQL::empty()
        .push(Token::SELECT)
        .push(Token::STAR)
        .push(Token::FROM)
        .append(SQL::ident("users"));
    let result = sql.sql();
    assert_eq!(result, "SELECT * FROM \"users\"");
}

#[test]
fn test_sql_append_no_std() {
    let sql1: SQL<'_, TestValue> = SQL::raw("SELECT");
    let sql2: SQL<'_, TestValue> = SQL::raw("FROM users");
    let combined = sql1.append(sql2);
    let result = combined.sql();
    assert_eq!(result, "SELECT FROM users");
}

#[test]
fn test_sql_clone_no_std() {
    let sql: SQL<'_, TestValue> = SQL::raw("test");
    let cloned = sql.clone();
    assert_eq!(sql.sql(), cloned.sql());
}

#[test]
fn test_tokens_no_std() {
    // Verify tokens work in no_std
    assert_eq!(Token::SELECT.as_str(), "SELECT");
    assert_eq!(Token::FROM.as_str(), "FROM");
    assert_eq!(Token::WHERE.as_str(), "WHERE");
    assert_eq!(Token::AND.as_str(), "AND");
    assert_eq!(Token::OR.as_str(), "OR");
}

#[test]
fn test_sql_builder_pattern_no_std() {
    let sql: SQL<'_, TestValue> = SQL::empty()
        .push(Token::SELECT)
        .append(SQL::ident("id"))
        .push(Token::COMMA)
        .append(SQL::ident("name"))
        .push(Token::FROM)
        .append(SQL::ident("users"))
        .push(Token::WHERE)
        .append(SQL::ident("active"))
        .push(Token::EQ)
        .append(SQL::raw("1"));

    let result = sql.sql();
    assert_eq!(
        result,
        "SELECT \"id\", \"name\" FROM \"users\" WHERE \"active\" = 1"
    );
}

fn joined_star_sql<V: SQLParam>() -> alloc::string::String {
    let users = const { &TableRef::sql("users", &["id", "name"]) };
    let posts = const { &TableRef::sql("posts", &["id", "user_id"]) };
    let sql: SQL<'_, V> = SQL::from(Token::SELECT)
        .push(Token::FROM)
        .append(SQL::table(users))
        .append(SQL::raw("INNER JOIN"))
        .append(SQL::table(posts))
        .push(Token::ON)
        .append(SQL::raw("1 = 1"));

    sql.sql()
}

#[test]
fn test_select_star_expands_joined_tables_for_every_dialect() {
    assert_eq!(
        joined_star_sql::<TestValue>(),
        "SELECT \"users\".\"id\", \"users\".\"name\", \"posts\".\"id\", \"posts\".\"user_id\" FROM \"users\" INNER JOIN \"posts\" ON 1 = 1"
    );
    assert_eq!(
        joined_star_sql::<PostgresTestValue>(),
        "SELECT \"users\".\"id\", \"users\".\"name\", \"posts\".\"id\", \"posts\".\"user_id\" FROM \"users\" INNER JOIN \"posts\" ON 1 = 1"
    );
    assert_eq!(
        joined_star_sql::<MySQLTestValue>(),
        "SELECT `users`.`id`, `users`.`name`, `posts`.`id`, `posts`.`user_id` FROM `users` INNER JOIN `posts` ON 1 = 1"
    );
}

fn set_operation_star_sql<V: SQLParam>() -> alloc::string::String {
    let users = const { &TableRef::sql("users", &["id", "name"]) };
    let posts = const { &TableRef::sql("posts", &["id", "user_id"]) };
    let sql: SQL<'_, V> = SQL::from(Token::SELECT)
        .push(Token::FROM)
        .append(SQL::table(users))
        .push(Token::UNION)
        .push(Token::SELECT)
        .push(Token::FROM)
        .append(SQL::table(posts));

    sql.sql()
}

#[test]
fn test_select_star_stops_at_set_operation_for_every_dialect() {
    assert_eq!(
        set_operation_star_sql::<TestValue>(),
        "SELECT \"users\".\"id\", \"users\".\"name\" FROM \"users\" UNION SELECT \"posts\".\"id\", \"posts\".\"user_id\" FROM \"posts\""
    );
    assert_eq!(
        set_operation_star_sql::<PostgresTestValue>(),
        "SELECT \"users\".\"id\", \"users\".\"name\" FROM \"users\" UNION SELECT \"posts\".\"id\", \"posts\".\"user_id\" FROM \"posts\""
    );
    assert_eq!(
        set_operation_star_sql::<MySQLTestValue>(),
        "SELECT `users`.`id`, `users`.`name` FROM `users` UNION SELECT `posts`.`id`, `posts`.`user_id` FROM `posts`"
    );
}

fn returning_table_sql<V: SQLParam>(table: &'static TableRef) -> alloc::string::String {
    let deleted = SQL::<V>::raw("DELETE FROM").append(SQL::table(table));
    deleted
        .push(Token::RETURNING)
        .append(SQL::table(table))
        .sql()
}

#[test]
fn returning_a_table_lists_its_columns_for_every_dialect() {
    let users = const { &TableRef::sql("users", &["id", "name"]) };
    assert_eq!(
        returning_table_sql::<TestValue>(users),
        r#"DELETE FROM "users" RETURNING "users"."id", "users"."name""#
    );
    let unknown = const { &TableRef::sql("users", &[]) };
    // SQLite takes no `table.*` here.
    assert_eq!(
        returning_table_sql::<TestValue>(unknown),
        r#"DELETE FROM "users" RETURNING *"#
    );
    assert_eq!(
        returning_table_sql::<PostgresTestValue>(unknown),
        r#"DELETE FROM "users" RETURNING "users".*"#
    );
}

// ---- Identifier-injection hardening (CWE-89) ----
//
// Identifiers must escape embedded double-quote characters by doubling them
// (`"` -> `""`), matching how both PostgreSQL and SQLite decode delimited
// identifiers. Without this, a malicious identifier like `a" OR 1=1 --`
// could close the quoted identifier and inject arbitrary SQL.

#[test]
fn test_ident_escapes_embedded_double_quote() {
    let sql: SQL<'_, TestValue> = SQL::ident(r#"weird"name"#);
    assert_eq!(sql.sql(), r#""weird""name""#);
}

#[test]
fn test_ident_escapes_injection_attempt() {
    // Classic identifier-injection payload: close the quote, inject, comment
    // out the trailing quote. After escaping, the inner `"` must become `""`
    // so the whole thing stays a single quoted identifier.
    let sql: SQL<'_, TestValue> = SQL::ident(r#"a" OR 1=1; --"#);
    assert_eq!(sql.sql(), r#""a"" OR 1=1; --""#);
}

#[test]
fn test_ident_preserves_plain_names() {
    // Fast path: no embedded quotes, output unchanged.
    let sql: SQL<'_, TestValue> = SQL::ident("users");
    assert_eq!(sql.sql(), r#""users""#);
}

#[test]
fn test_alias_escapes_embedded_double_quote() {
    // `SQL::alias` writes the alias as an ident chunk too.
    let sql: SQL<'_, TestValue> = SQL::raw("1").alias(r#"evil" ignored"#);
    assert_eq!(sql.sql(), r#"1 AS "evil"" ignored""#);
}
