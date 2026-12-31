//! Row locking clauses (`FOR UPDATE`, `FOR SHARE`, ...).

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::*;
use drizzle::core::expr::*;
use drizzle::postgres::prelude::*;

#[drizzle::test]
fn every_lock_strength_and_wait_policy_runs(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([InsertSimple::new("a"), InsertSimple::new("b")])
        .execute();

    macro_rules! locks {
        ($($lock:literal => $($method:ident($($table:ident)?)).+;)+) => {$(
            let stmt = db
                .select(())
                .from(simple)
                .r#where(eq(simple.name, "a"))
                .$($method($($table)?)).+;
            let sql = stmt.to_sql().sql();
            assert!(sql.ends_with(concat!("\"name\" = $1 ", $lock)), "{sql}");
            let rows: Vec<SelectSimple> = result!(stmt.all())?;
            assert_eq!(rows.len(), 1, "{}", $lock);
            assert_eq!(rows[0].name, "a", "{}", $lock);
        )+};
    }
    locks! {
        "FOR UPDATE" => for_update();
        "FOR SHARE" => for_share();
        "FOR NO KEY UPDATE" => for_no_key_update();
        "FOR KEY SHARE" => for_key_share();
        "FOR UPDATE NOWAIT" => for_update().nowait();
        "FOR UPDATE SKIP LOCKED" => for_update().skip_locked();
        r#"FOR UPDATE OF "simple""# => for_update().of(simple);
        r#"FOR SHARE OF "simple""# => for_share().of(simple);
    }
}

#[drizzle::test]
fn a_lock_follows_any_clause(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("alpha"),
            InsertSimple::new("beta"),
            InsertSimple::new("gamma"),
        ])
        .execute();

    let from = db.select(simple.name).from(simple).for_update();
    assert!(from.to_sql().sql().ends_with(r#"FROM "simple" FOR UPDATE"#));
    let names: Vec<String> = from.all();
    assert_eq!(names.len(), 3);

    let ordered = db
        .select(simple.name)
        .from(simple)
        .order_by([desc(simple.name)])
        .for_update();
    assert!(ordered.to_sql().sql().ends_with("DESC FOR UPDATE"));
    let names: Vec<String> = ordered.all();
    assert_eq!(names, ["gamma", "beta", "alpha"]);

    let limited = db.select(simple.name).from(simple).limit(2).for_update();
    assert!(limited.to_sql().sql().ends_with("LIMIT $1 FOR UPDATE"));
    let names: Vec<String> = limited.all();
    assert_eq!(names.len(), 2);
}

#[drizzle::test]
fn for_update_of_joined_tables(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    tag!(Other, "other");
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

    tag!(Named, "named");
    let named = db
        .select((simple.id, simple.name))
        .from(simple)
        .alias(Named);
    let (id, name) = named.fields();
    let rows: Vec<(i32, String)> = db
        .select((simple.id, name))
        .from(simple)
        .join((named, eq(id, simple.id)))
        .for_update()
        .all();
    assert_eq!(rows.len(), 1);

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
