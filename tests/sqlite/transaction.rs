#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

#[cfg(feature = "turso")]
use crate::common::schema::sqlite::SelectSimple;
use crate::common::schema::sqlite::{InsertSimple, SimpleSchema};
use drizzle::core::expr::*;
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::prelude::*;

#[drizzle::test]
fn every_transaction_type_commits(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    for tx_type in [
        SQLiteTransactionType::Deferred,
        SQLiteTransactionType::Immediate,
        SQLiteTransactionType::Exclusive,
    ] {
        result!(db.transaction(tx_type, |tx| {
            let name = format!("{tx_type:?}");
            result!(
                tx.insert(simple)
                    .values([InsertSimple::new(name.as_str())])
                    .execute()
            )?;
            Ok(())
        }))?;
    }
    let names: Vec<String> = db
        .select(simple.name)
        .from(simple)
        .order_by(simple.id)
        .all();
    assert_eq!(names, ["Deferred", "Immediate", "Exclusive"]);
}

/// Fifty savepoints deep; the one at depth 40 fails, and the level around it
/// goes on.
#[cfg(feature = "rusqlite")]
#[test]
fn deeply_nested_savepoints_roll_back_to_the_failed_one() -> drizzle::Result<()> {
    use drizzle::error::DrizzleError;

    const DEPTH: usize = 50;
    const FAILS: usize = 40;

    fn insert<S>(
        tx: &drizzle::sqlite::rusqlite::Transaction<'_, S>,
        name: &str,
    ) -> drizzle::Result<()> {
        tx.inner()
            .execute("INSERT INTO simple (name) VALUES (?1)", [name])?;
        Ok(())
    }

    fn nest<S>(
        tx: &drizzle::sqlite::rusqlite::Transaction<'_, S>,
        depth: usize,
        fails: Option<usize>,
    ) -> drizzle::Result<()> {
        if depth == DEPTH {
            return Ok(());
        }
        let nested: drizzle::Result<()> = tx.savepoint(|tx| {
            insert(tx, &format!("depth {depth}"))?;
            if Some(depth) == fails {
                return Err(DrizzleError::Other("rollback".into()));
            }
            nest(tx, depth + 1, fails)
        });
        if nested.is_err() && Some(depth) == fails {
            return insert(tx, "recovered");
        }
        nested
    }

    for (fails, depths, recovered) in [(None, DEPTH, 0), (Some(FAILS), FAILS, 1)] {
        let (mut db, SimpleSchema { simple }) =
            crate::common::helpers::rusqlite_setup::setup_db::<SimpleSchema>();
        db.transaction(SQLiteTransactionType::Deferred, |tx| nest(tx, 0, fails))?;
        let mut expected: Vec<String> = (0..depths).map(|depth| format!("depth {depth}")).collect();
        expected.extend(vec!["recovered".to_string(); recovered]);
        let names: Vec<String> = db
            .select(simple.name)
            .from(simple)
            .order_by(simple.id)
            .all()?;
        assert_eq!(names, expected);
    }
    Ok(())
}

#[drizzle::test]
fn an_owned_statement_binds_closure_local_by_reference(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([InsertSimple::new("Alice"), InsertSimple::new("Bob")])
        .execute();

    let name = simple.name.placeholder("name");

    // A borrowed statement pins its bindings to the statement's own lifetime,
    // so a value built inside the closure cannot be bound by reference.
    // `into_owned` gives the executors a fresh per-call lifetime instead, so
    // closure-local values bind borrowed — no clone of the bound value.
    let by_name = db
        .select(simple.name)
        .from(simple)
        .r#where(eq(simple.name, name))
        .prepare()
        .into_owned();

    let found = result!(db.transaction(SQLiteTransactionType::Deferred, |tx| {
        let wanted = String::from("Ali") + "ce";
        let names: Vec<String> = result!(by_name.all(tx.inner(), [name.bind(wanted.as_str())]))?;
        Ok(names)
    }));

    assert_eq!(found?, ["Alice"]);
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn turso_owned_prepared_query_survives_transaction_rollback() -> drizzle::Result<()> {
    let (mut db, SimpleSchema { simple }) =
        crate::common::helpers::turso_setup::setup_db::<SimpleSchema>().await;
    let prepared = db.select(()).from(simple).prepare().into_owned();

    let rolled_back: drizzle::Result<()> = db
        .transaction(TransactionConfig::Deferred, async |tx| {
            tx.insert(simple)
                .value(InsertSimple::new("rolled back"))
                .execute()
                .await?;
            Err(drizzle::error::DrizzleError::Other("rollback".into()))
        })
        .await;
    assert!(rolled_back.is_err());

    let rows: Vec<SelectSimple> = prepared.all(db.conn(), []).await?;
    assert!(rows.is_empty());
    Ok(())
}

// Static assertion: a stored prepared statement is Send + Sync
#[cfg(feature = "rusqlite")]
#[test]
fn owned_prepared_statements_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<
        drizzle_core::prepared::PreparedStatement<
            'static,
            drizzle::sqlite::values::SQLiteValue<'static>,
        >,
    >();
}
