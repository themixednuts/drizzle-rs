//! Statements that the libsql driver keeps compiled between runs.

#![cfg(feature = "libsql")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use crate::common::helpers::{TempFile, TestDb, libsql_setup::setup_db};
use crate::common::schema::sqlite::{
    InsertSimple, SelectSimple, Simple, SimpleSchema, UpdateSimple,
};
use drizzle::core::SQLColumn;
use drizzle::core::expr::{eq, in_array};
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::libsql::{Drizzle, Transaction};
use libsql::{AuthAction, Authorization};

type Db = TestDb<Drizzle<SimpleSchema>, TempFile>;

/// Counts the `SELECT` and `UPDATE` statements that SQLite compiles.
#[derive(Clone, Default)]
struct Compiled(Arc<AtomicUsize>);

impl Compiled {
    async fn database() -> (Self, Db, Simple) {
        let (db, SimpleSchema { simple }) = setup_db::<SimpleSchema>().await;
        db.insert(simple)
            .values([InsertSimple::new("one"), InsertSimple::new("two")])
            .execute()
            .await
            .expect("insert");

        let compiled = Self::default();
        let count = compiled.clone();
        db.conn()
            .authorizer(Some(Arc::new(move |context| {
                if matches!(
                    context.action,
                    AuthAction::Select | AuthAction::Update { .. }
                ) {
                    count.0.fetch_add(1, Ordering::Relaxed);
                }
                Authorization::Allow
            })))
            .expect("set the authorizer");
        (compiled, db, simple)
    }

    /// The statements compiled since the last call.
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::Relaxed)
    }
}

async fn rename(tx: &Transaction<SimpleSchema>, simple: Simple, id: i32, name: &str) {
    let changed = tx
        .update(simple)
        .set(UpdateSimple::default().with_name(name))
        .r#where(eq(simple.id, id))
        .execute()
        .await
        .expect("update");
    assert_eq!(changed, 1);
}

#[tokio::test]
async fn queries_that_take_turns_are_compiled_once() -> drizzle::Result<()> {
    let (compiled, db, simple) = Compiled::database().await;
    for _ in 0..5 {
        let names: Vec<String> = db.select(simple.name).from(simple).all().await?;
        assert_eq!(names, ["one", "two"]);
        let id: Option<i32> = db
            .select(simple.id)
            .from(simple)
            .r#where(eq(simple.name, "two"))
            .get()
            .await?;
        assert_eq!(id, Some(2));
    }
    assert_eq!(compiled.take(), 2);
    Ok(())
}

#[tokio::test]
async fn a_full_cache_forgets_the_statement_used_longest_ago() -> drizzle::Result<()> {
    let (compiled, db, simple) = Compiled::database().await;
    let run = async |last: i32| -> drizzle::Result<()> {
        // A list of another length is another statement.
        let _: Vec<i32> = db
            .select(simple.id)
            .from(simple)
            .r#where(in_array(simple.id, 0..=last))
            .all()
            .await?;
        Ok(())
    };
    for statement in 0..16 {
        run(statement).await?;
    }
    assert_eq!(compiled.take(), 16);

    run(0).await?;
    assert_eq!(compiled.take(), 0);
    run(16).await?;
    run(0).await?;
    assert_eq!(compiled.take(), 1);
    run(1).await?;
    assert_eq!(compiled.take(), 1);
    Ok(())
}

#[tokio::test]
async fn a_transaction_compiles_its_statements_once() -> drizzle::Result<()> {
    let (compiled, db, simple) = Compiled::database().await;
    for _ in 0..2 {
        db.transaction(SQLiteTransactionType::Deferred, async |tx| {
            for name in ["a", "b", "c"] {
                rename(tx, simple, 1, name).await;
                let found: Option<String> = tx
                    .select(simple.name)
                    .from(simple)
                    .r#where(eq(simple.id, 1))
                    .get()
                    .await?;
                assert_eq!(found.as_deref(), Some(name));
            }
            Ok(())
        })
        .await?;
        // One UPDATE and one SELECT. The next transaction can have another
        // connection, so it compiles its own.
        assert_eq!(compiled.take(), 2);
    }
    Ok(())
}

#[tokio::test]
async fn a_transaction_rolls_back_what_its_kept_statements_did() -> drizzle::Result<()> {
    let (_, db, simple) = Compiled::database().await;
    let rolled_back: drizzle::Result<()> = db
        .transaction(SQLiteTransactionType::Immediate, async |tx| {
            rename(tx, simple, 1, "lost").await;
            // `get` leaves the second row unread.
            let first: Option<SelectSimple> = tx.select(()).from(simple).get().await?;
            assert_eq!(first.expect("a row").name, "lost");
            let failed = tx.savepoint(async |inner| {
                rename(inner, simple, 2, "lost too").await;
                Err::<(), _>(drizzle::error::DrizzleError::Other("undo".into()))
            });
            assert!(failed.await.is_err());
            let names: Vec<String> = tx.select(simple.name).from(simple).all().await?;
            assert_eq!(names, ["lost", "two"]);
            Err(drizzle::error::DrizzleError::Other("undo".into()))
        })
        .await;
    assert!(rolled_back.is_err());

    db.transaction(SQLiteTransactionType::Immediate, async |tx| {
        let _: Option<SelectSimple> = tx.select(()).from(simple).get().await?;
        rename(tx, simple, 2, "kept").await;
        Ok(())
    })
    .await?;
    let names: Vec<String> = db.select(simple.name).from(simple).all().await?;
    assert_eq!(names, ["one", "kept"]);
    Ok(())
}

#[tokio::test]
async fn a_prepared_statement_is_compiled_once_on_a_handle() -> drizzle::Result<()> {
    let (compiled, db, simple) = Compiled::database().await;
    let id = simple.id.placeholder("id");
    let name = simple.name.placeholder("name");
    let find = db
        .select(simple.name)
        .from(simple)
        .r#where(eq(simple.id, id))
        .prepare();
    let update = db
        .update(simple)
        .set(UpdateSimple::default().with_name(name))
        .r#where(eq(simple.id, id))
        .prepare();

    for wanted in ["a", "b", "c"] {
        let binds = [name.bind(wanted), id.bind(1)];
        assert_eq!(update.execute(&db.db, binds).await?, 1);
        let found: Vec<String> = find.all(&db.db, [id.bind(1)]).await?;
        assert_eq!(found, [wanted]);
        let found: Option<String> = find.get(&db.db, [id.bind(2)]).await?;
        assert_eq!(found.as_deref(), Some("two"));
    }
    assert_eq!(compiled.take(), 2);

    db.transaction(SQLiteTransactionType::Deferred, async |tx| {
        for wanted in ["d", "e", "f"] {
            update.execute(tx, [name.bind(wanted), id.bind(1)]).await?;
            let found: Option<String> = find.get(tx, [id.bind(1)]).await?;
            assert_eq!(found.as_deref(), Some(wanted));
        }
        Ok(())
    })
    .await?;
    assert_eq!(compiled.take(), 2);

    // libsql's own connection has no place to keep it.
    for _ in 0..3 {
        let found: Vec<String> = find.all(db.conn(), [id.bind(1)]).await?;
        assert_eq!(found, ["f"]);
    }
    assert_eq!(compiled.take(), 3);
    Ok(())
}

#[tokio::test]
async fn a_failed_prepared_statement_leaves_nothing_behind() -> drizzle::Result<()> {
    let (_, db, simple) = Compiled::database().await;
    let id = simple.id.placeholder("id");
    let insert = db
        .insert(simple)
        .values([InsertSimple::new("three").with_id(id)])
        .prepare();
    assert!(insert.execute(&db.db, [id.bind(1)]).await.is_err());
    assert_eq!(insert.execute(&db.db, [id.bind(3)]).await?, 1);
    assert!(insert.execute(&db.db, [id.bind(3)]).await.is_err());
    let ids: Vec<i32> = db.select(simple.id).from(simple).all().await?;
    assert_eq!(ids, [1, 2, 3]);
    Ok(())
}

#[tokio::test]
async fn kept_statements_follow_a_schema_change() -> drizzle::Result<()> {
    let (_, db, simple) = Compiled::database().await;
    for _ in 0..2 {
        let rows: Vec<SelectSimple> = db.select(()).from(simple).all().await?;
        assert_eq!(rows.len(), 2);
        db.execute(drizzle::sql!("ALTER TABLE simple RENAME TO other"))
            .await?;
        let gone: drizzle::Result<Vec<SelectSimple>> = db.select(()).from(simple).all().await;
        assert!(gone.is_err());
        db.execute(drizzle::sql!("ALTER TABLE other RENAME TO simple"))
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_hand_written_transaction_reuses_the_statements() -> drizzle::Result<()> {
    let (compiled, db, simple) = Compiled::database().await;
    for name in ["a", "b"] {
        db.conn().execute("BEGIN", ()).await?;
        db.update(simple)
            .set(UpdateSimple::default().with_name(name))
            .r#where(eq(simple.id, 1))
            .execute()
            .await?;
        let names: Vec<String> = db.select(simple.name).from(simple).all().await?;
        assert_eq!(names, [name, "two"]);
        db.conn().execute("ROLLBACK", ()).await?;
    }
    assert_eq!(compiled.take(), 2);
    Ok(())
}

#[tokio::test]
async fn a_placeholder_without_a_value_is_an_error() -> drizzle::Result<()> {
    let (_, db, simple) = Compiled::database().await;
    let deleted = db
        .delete(simple)
        .r#where(eq(simple.id, 1))
        .execute()
        .await?;
    assert_eq!(deleted, 1);

    // The same SQL, so it must not run with the value above.
    let id = simple.id.placeholder("id");
    let unbound = db.delete(simple).r#where(eq(simple.id, id)).execute().await;
    assert!(unbound.is_err());
    let unbound: drizzle::Result<Vec<SelectSimple>> = db
        .select(())
        .from(simple)
        .r#where(eq(simple.id, id))
        .all()
        .await;
    assert!(unbound.is_err());
    let unbound = db
        .select(())
        .from(simple)
        .r#where(eq(simple.id, id))
        .rows::<SelectSimple, _>()
        .await;
    assert!(unbound.is_err());
    Ok(())
}

#[cfg(feature = "query")]
#[tokio::test]
async fn prepared_statements_send_positions() {
    let (db, SimpleSchema { simple }) = setup_db::<SimpleSchema>().await;
    let name = simple.name.placeholder("name");

    let select = db
        .select(simple.id)
        .from(simple)
        .r#where(eq(simple.name, name))
        .prepare();
    assert!(select.sql().ends_with(r#""name" = ?"#), "{}", select.sql());

    let query = db.query(simple).r#where(eq(simple.name, name)).prepare();
    assert!(!query.sql().contains(":name"), "{}", query.sql());
}
