#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]
use crate::common::schema::sqlite::{InsertSimple, SelectSimple, SimpleSchema, UpdateSimple};
use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;

#[cfg(feature = "turso")]
#[SQLiteTable(STRICT)]
struct StrictAutoRow {
    #[column(PRIMARY)]
    id: i64,
    marker: Option<Vec<u8>>,
    name: String,
}

#[cfg(feature = "turso")]
#[derive(SQLiteSchema)]
struct StrictAutoSchema {
    rows: StrictAutoRow,
}

#[drizzle::test]
fn insert_from_select(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    let stmt = db
        .insert(simple)
        .select_raw(SQL::raw("SELECT 42, 'from_select'"));

    assert_eq!(
        stmt.to_sql().sql(),
        r#"INSERT INTO "simple" SELECT 42, 'from_select'"#
    );

    let rows = stmt.execute();
    assert_eq!(rows, 1);

    let results: Vec<SelectSimple> = db
        .select((simple.id, simple.name))
        .from(simple)
        .r#where(eq(simple.id, 42))
        .all();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "from_select");
}

#[drizzle::test]
fn insert_select_followed_by_upsert_parses(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .value(InsertSimple::new("original").with_id(7))
        .execute();

    // Re-inserting every row conflicts on the primary key. SQLite reads an
    // `ON` right after the source's FROM clause as a join constraint, so the
    // source needs a `WHERE true` before the upsert clause.
    let source = db.select((simple.id, simple.name)).from(simple);
    let stmt = db.insert(simple).select(source).on_conflict_do_nothing();
    assert_eq!(
        stmt.to_sql().sql(),
        r#"INSERT INTO "simple" ("id", "name") SELECT "simple"."id", "simple"."name" FROM "simple" WHERE true ON CONFLICT DO NOTHING"#
    );
    stmt.execute();

    let source = db.select((simple.id, simple.name)).from(simple);
    db.insert(simple)
        .select(source)
        .on_conflict(simple.id)
        .do_update(UpdateSimple::default().with_name("updated"))
        .execute();

    // A source that already ends in WHERE is left alone.
    let filtered = db
        .select((simple.id, simple.name))
        .from(simple)
        .r#where(eq(simple.id, 7));
    let stmt = db.insert(simple).select(filtered).on_conflict_do_nothing();
    assert_eq!(
        stmt.to_sql().sql(),
        r#"INSERT INTO "simple" ("id", "name") SELECT "simple"."id", "simple"."name" FROM "simple" WHERE "simple"."id" = ? ON CONFLICT DO NOTHING"#
    );
    stmt.execute();

    let rows: Vec<SelectSimple> = db.select((simple.id, simple.name)).from(simple).all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "updated");
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn turso_get_finishes_returning_cursor_before_another_connection_writes() {
    let file = crate::common::helpers::TempFile::new();
    let database = turso::Builder::new_local(file.path())
        .experimental_index_method(true)
        .experimental_mvcc_passive_checkpoint(true)
        .build()
        .await
        .expect("build Turso database");
    let first_connection = database.connect().expect("first connection");
    let second_connection = database.connect().expect("second connection");
    second_connection
        .busy_timeout(std::time::Duration::from_millis(50))
        .expect("set writer busy timeout");
    let (mut first, SimpleSchema { simple }) =
        drizzle::sqlite::turso::Drizzle::<SimpleSchema>::new(first_connection);
    let (second, _) = drizzle::sqlite::turso::Drizzle::<SimpleSchema>::new(second_connection);
    first.create().await.expect("create schema");

    let missing: drizzle::Result<Option<SelectSimple>> = first
        .select(())
        .from(simple)
        .r#where(eq(simple.id, 999))
        .limit(1)
        .get()
        .await;
    assert!(matches!(missing, Ok(None)), "{missing:?}");

    let returned: SelectSimple = first
        .insert(simple)
        .values([InsertSimple::new("first").with_id(1)])
        .returning(())
        .get()
        .await
        .expect("insert returning one row")
        .expect("a row");
    assert_eq!(returned.id, 1);

    second
        .insert(simple)
        .values([InsertSimple::new("second").with_id(2)])
        .execute()
        .await
        .expect("the completed returning cursor must release its write transaction");

    let prepared = first
        .insert(simple)
        .values([InsertSimple::new("prepared").with_id(3)])
        .returning(())
        .prepare();
    let returned: SelectSimple = prepared
        .get(first.conn(), [])
        .await
        .expect("prepared insert returning one row")
        .expect("a row");
    assert_eq!(returned.id, 3);

    second
        .insert(simple)
        .values([InsertSimple::new("after-prepared").with_id(4)])
        .execute()
        .await
        .expect("the completed prepared cursor must release its write transaction");

    first
        .transaction(
            drizzle::sqlite::connection::SQLiteTransactionType::Immediate,
            async |transaction| {
                let returned: SelectSimple = transaction
                    .insert(simple)
                    .values([InsertSimple::new("transaction").with_id(5)])
                    .returning(())
                    .get()
                    .await?
                    .expect("a row");
                assert_eq!(returned.id, 5);
                Ok(())
            },
        )
        .await
        .expect("commit insert returning transaction");

    let visible: Vec<SelectSimple> = second.select(()).from(simple).all().await.unwrap();
    assert_eq!(visible.len(), 5);

    let mut transaction_context = first.clone();
    transaction_context
        .transaction(
            drizzle::sqlite::connection::SQLiteTransactionType::Immediate,
            async |transaction| {
                let existing: Vec<SelectSimple> = transaction
                    .select(())
                    .from(simple)
                    .r#where(eq(simple.id, 6))
                    .all()
                    .await?;
                assert!(existing.is_empty());
                let _: SelectSimple = transaction
                    .insert(simple)
                    .values([InsertSimple::new("cloned-transaction").with_id(6)])
                    .returning(())
                    .get()
                    .await?
                    .expect("a row");
                transaction
                    .update(simple)
                    .set(UpdateSimple::default().with_name("updated-cloned-transaction"))
                    .r#where(eq(simple.id, 6))
                    .execute()
                    .await?;
                Ok(())
            },
        )
        .await
        .expect("commit cloned transaction context");

    let visible: Vec<SelectSimple> = second.select(()).from(simple).all().await.unwrap();
    assert_eq!(visible.len(), 6);
    assert_eq!(
        visible.iter().find(|row| row.id == 6).unwrap().name,
        "updated-cloned-transaction"
    );
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn turso_strict_insert_returning_generates_integer_primary_key() {
    let database = turso::Builder::new_local(":memory:")
        .build()
        .await
        .expect("build Turso database");
    let connection = database.connect().expect("connect Turso database");
    let (mut db, StrictAutoSchema { rows }) =
        drizzle::sqlite::turso::Drizzle::<StrictAutoSchema>::new(connection);
    db.create().await.expect("create strict schema");

    let returned: SelectStrictAutoRow = db
        .transaction(
            drizzle::sqlite::connection::SQLiteTransactionType::Immediate,
            async |transaction| {
                transaction
                    .insert(rows)
                    .values([InsertStrictAutoRow::new("generated")])
                    .returning(())
                    .get()
                    .await
            },
        )
        .await
        .expect("insert returning must observe SQLite's generated rowid")
        .expect("a row");

    assert_eq!(returned.id, 1);
    assert_eq!(returned.marker, None);
    assert_eq!(returned.name, "generated");
}

#[test]
#[should_panic(expected = "does not fit a `i64` column")]
fn out_of_range_setter_argument_panics_instead_of_storing_null() {
    // `u64::MAX` has no `i64` value. This used to insert NULL.
    let _: SQLiteInsertValue<'_, SQLiteValue<'_>, i64> = u64::MAX.into();
}

#[drizzle::test]
fn get_does_not_leave_its_statement_running(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(1),
            InsertSimple::new("b").with_id(2),
        ])
        .execute();

    // `get()` reads the first of two rows. A statement left mid-step (libsql
    // cached it that way) keeps its table in use, so dropping the table
    // failed with "database table is locked".
    let first: SelectSimple = db
        .select((simple.id, simple.name))
        .from(simple)
        .order_by([asc(simple.id)])
        .get()
        .expect("a row");
    assert_eq!(first.id, 1);
    result!(db.execute(SQL::raw(r#"DROP TABLE "simple""#)))?;
}
