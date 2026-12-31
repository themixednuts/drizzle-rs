//! Handles of the async SQLite drivers.

#![cfg(any(feature = "libsql", feature = "turso"))]

#[cfg(feature = "libsql")]
use crate::common::helpers::libsql_setup;
#[cfg(feature = "turso")]
use crate::common::helpers::turso_setup;
use crate::common::schema::sqlite::{InsertSimple, SelectSimple, SimpleSchema};
use drizzle::sqlite::connection::SQLiteTransactionType;

#[cfg(feature = "libsql")]
crate::common::async_handle::shared_async_handle_suite!(libsql_handle, libsql_setup, sqlite);
#[cfg(feature = "turso")]
crate::common::async_handle::shared_async_handle_suite!(turso_handle, turso_setup, sqlite);

#[cfg(feature = "libsql")]
#[tokio::test]
async fn transaction_works_with_outstanding_clone() {
    let (db, SimpleSchema { simple }) = libsql_setup::setup_db::<SimpleSchema>().await;

    db.insert(simple)
        .values([InsertSimple::new("before_tx")])
        .execute()
        .await
        .unwrap();

    // Create a clone — libsql transaction takes &self, so this should work
    let _clone = db.db.clone();

    let result = db
        .transaction(SQLiteTransactionType::default(), async |tx| {
            tx.insert(simple)
                .values([InsertSimple::new("in_tx")])
                .execute()
                .await?;
            Ok(())
        })
        .await;

    assert!(result.is_ok());

    let results: Vec<SelectSimple> = db
        .select((simple.id, simple.name))
        .from(simple)
        .all()
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn clone_transaction_in_spawned_task() {
    let (db, SimpleSchema { simple }) = turso_setup::setup_db::<SimpleSchema>().await;

    db.insert(simple)
        .values([InsertSimple::new("before_tx")])
        .execute()
        .await
        .unwrap();

    // Clone, move into spawn, run a transaction there
    let mut db_clone = db.db.clone();
    let handle = tokio::spawn(async move {
        db_clone
            .transaction(SQLiteTransactionType::default(), async |tx| {
                tx.insert(simple)
                    .values([InsertSimple::new("in_spawn_tx")])
                    .execute()
                    .await?;
                Ok(())
            })
            .await
            .unwrap();
    });

    handle.await.unwrap();

    // Original db sees the committed data
    let results: Vec<SelectSimple> = db
        .select((simple.id, simple.name))
        .from(simple)
        .all()
        .await
        .unwrap();
    assert_eq!(results.len(), 2);

    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"before_tx"));
    assert!(names.contains(&"in_spawn_tx"));
}
