//! PostgreSQL FOR UPDATE/SHARE row locking tests
//!
//! Tests for PostgreSQL-specific row locking clauses.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::*;
use drizzle::core::expr::*;
use drizzle::postgres::prelude::*;

// Test SQL generation for FOR UPDATE clause
#[drizzle::test]
fn for_update_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("lock_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "lock_test"))
        .for_update();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR UPDATE"),
        "Expected FOR UPDATE in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "lock_test");
}

// Test SQL generation for FOR SHARE clause
#[drizzle::test]
fn for_share_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("share_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "share_test"))
        .for_share();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR") && sql.contains("SHARE"),
        "Expected FOR SHARE in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "share_test");
}

// Test SQL generation for FOR NO KEY UPDATE clause
#[drizzle::test]
fn for_no_key_update_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("nku_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "nku_test"))
        .for_no_key_update();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR NO KEY UPDATE"),
        "Expected FOR NO KEY UPDATE in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "nku_test");
}

// Test SQL generation for FOR KEY SHARE clause
#[drizzle::test]
fn for_key_share_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("ks_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "ks_test"))
        .for_key_share();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR KEY") && sql.contains("SHARE"),
        "Expected FOR KEY SHARE in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "ks_test");
}

// Test SQL generation for FOR UPDATE with NOWAIT
#[drizzle::test]
fn for_update_nowait_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("nowait_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "nowait_test"))
        .for_update()
        .nowait();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR UPDATE"),
        "Expected FOR UPDATE in SQL: {}",
        sql
    );
    assert!(sql.contains("NOWAIT"), "Expected NOWAIT in SQL: {}", sql);

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "nowait_test");
}

// Test SQL generation for FOR UPDATE with SKIP LOCKED
#[drizzle::test]
fn for_update_skip_locked_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("skip_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "skip_test"))
        .for_update()
        .skip_locked();

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR UPDATE"),
        "Expected FOR UPDATE in SQL: {}",
        sql
    );
    assert!(
        sql.contains("SKIP LOCKED"),
        "Expected SKIP LOCKED in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "skip_test");
}

// Test SQL generation for FOR UPDATE OF table
#[drizzle::test]
fn for_update_of_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("of_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "of_test"))
        .for_update()
        .of(simple);

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR UPDATE OF"),
        "Expected FOR UPDATE OF in SQL: {}",
        sql
    );
    // Verify unqualified table name is used.
    assert!(
        sql.contains(r#"OF "simple""#),
        "Expected unqualified table name in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "of_test");
}

// Test SQL generation for FOR SHARE OF table
#[drizzle::test]
fn for_share_of_sql_generation(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("share_of_test")])
        .execute();

    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "share_of_test"))
        .for_share()
        .of(simple);

    let sql = stmt.to_sql().sql();

    assert!(
        sql.contains("FOR") && sql.contains("SHARE OF"),
        "Expected FOR SHARE OF in SQL: {}",
        sql
    );
    // Verify unqualified table name is used.
    assert!(
        sql.contains(r#"OF "simple""#),
        "Expected unqualified table name in SQL: {}",
        sql
    );

    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "share_of_test");
}

// Test FOR UPDATE from different states (FROM, WHERE, ORDER BY)
#[drizzle::test]
fn for_update_from_different_states(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([
            InsertSimple::new("alpha"),
            InsertSimple::new("beta"),
            InsertSimple::new("gamma"),
        ])
        .execute();

    // From SelectFromSet
    let stmt = db.select(()).from(simple).for_update();
    let sql = stmt.to_sql().sql();
    assert!(sql.contains("FOR UPDATE"));
    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 3);

    // From SelectWhereSet
    let stmt = db
        .select(())
        .from(simple)
        .r#where(eq(simple.name, "alpha"))
        .for_update();
    let sql = stmt.to_sql().sql();
    assert!(sql.contains("FOR UPDATE"));
    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "alpha");

    // From SelectOrderSet
    let stmt = db
        .select(())
        .from(simple)
        .order_by([drizzle_core::asc(simple.name)])
        .for_update();
    let sql = stmt.to_sql().sql();
    assert!(sql.contains("FOR UPDATE"));
    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].name, "alpha");

    // From SelectLimitSet
    let stmt = db.select(()).from(simple).limit(2).for_update();
    let sql = stmt.to_sql().sql();
    assert!(sql.contains("FOR UPDATE"));
    let results: Vec<SelectSimple> = stmt.all();
    assert_eq!(results.len(), 2);
}

// Test actual execution of FOR UPDATE (locks rows)
#[drizzle::test]
fn for_update_execution(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    // Insert test data
    let stmt = db.insert(simple).values([InsertSimple::new("test_lock")]);
    stmt.execute();

    // Execute SELECT FOR UPDATE
    let stmt = db
        .select((simple.id, simple.name))
        .from(simple)
        .r#where(eq(simple.name, "test_lock"))
        .for_update();

    let results: Vec<SelectSimple> = stmt.all();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "test_lock");
}

#[drizzle::test]
fn for_update_of_joined_tables(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    struct Other;
    impl drizzle::core::Tag for Other {
        const NAME: &'static str = "other";
    }
    let other = Simple::alias::<Other>();

    db.insert(simple)
        .values([InsertSimple::new("joined_lock")])
        .execute();

    let stmt = db
        .select((simple.name, other.name))
        .from(simple)
        .join((other, eq(other.id, simple.id)))
        .for_update();
    let rows: Vec<(String, String)> = stmt.all();
    assert_eq!(
        rows,
        [("joined_lock".to_string(), "joined_lock".to_string())]
    );

    // PostgreSQL cannot lock the side of an outer join that may be missing.
    let stmt = db
        .select((simple.name, other.name))
        .from(simple)
        .left_join((other, gt(other.id, simple.id)))
        .for_update()
        .of(simple)
        .skip_locked();
    assert!(
        stmt.to_sql()
            .sql()
            .ends_with(r#"FOR UPDATE OF "simple" SKIP LOCKED"#)
    );
    let rows: Vec<(String, Option<String>)> = stmt.all();
    assert_eq!(rows, [("joined_lock".to_string(), None)]);
}
