//! `mysql_async`-only pool, runtime, and delayed-drop contracts.

use crate::common::{
    helpers::{DatabaseGuard, mysql_async_setup},
    schema::mysql::*,
};
use drizzle::{
    core::{
        SQL,
        expr::{count, eq},
    },
    migrations::{Migration, Snapshot, Tracking},
    mysql::{mysql_async::Drizzle, prelude::*},
};
use mysql_async::{Pool, PoolConstraints, PoolOpts, prelude::Queryable as _};

fn pool() -> Pool {
    let constraints = PoolConstraints::new(1, 1).expect("valid one-connection pool constraints");
    let options = mysql_async::OptsBuilder::from_opts(mysql_async_setup::options())
        .pool_opts(PoolOpts::default().with_constraints(constraints));
    Pool::new(options)
}

async fn setup_pool() -> (Drizzle<Pool, TestSchema>, TestSchema, DatabaseGuard) {
    let guard = mysql_async_setup::empty_database().await;
    let (db, schema) = Drizzle::<_, TestSchema>::new(pool());
    db.create().await.expect("create MySQL test schema");
    (db, schema, guard)
}

#[tokio::test]
async fn direct_connection_access_reestablishes_session_invariants() -> drizzle::Result<()> {
    let _guard = mysql_async_setup::empty_database().await;
    let connection = mysql_async_setup::connect().await;
    let (mut db, TestSchema { users, .. }) = Drizzle::new(connection);
    db.create().await?;

    db.conn_mut()
        .query_drop(
            "SET SESSION time_zone = '+01:00', sql_mode = CONCAT_WS(',', @@SESSION.sql_mode, 'NO_UNSIGNED_SUBTRACTION', 'REAL_AS_FLOAT')",
        )
        .await
        .expect("change session state");
    let _: i64 = db.select(count(users.id)).from(users).get().await?;

    let mode: Option<String> = db
        .conn_mut()
        .query_first("SELECT @@SESSION.sql_mode")
        .await
        .expect("read sql_mode");
    let timezone: Option<String> = db
        .conn_mut()
        .query_first("SELECT @@SESSION.time_zone")
        .await
        .expect("read time zone");
    let mode = mode.unwrap_or_default();
    assert!(!mode.contains("NO_UNSIGNED_SUBTRACTION"));
    assert!(!mode.contains("REAL_AS_FLOAT"));
    assert_eq!(timezone.as_deref(), Some("+00:00"));
    Ok(())
}

#[test]
fn pool_construction_is_lazy_and_runtime_owned_by_first_checkout() {
    let pool = pool();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build Tokio runtime");
    runtime.block_on(async move {
        let mut connection = pool.get_conn().await.expect("first checkout binds runtime");
        connection
            .ping()
            .await
            .expect("connection works on owner runtime");
        drop(connection);
        pool.disconnect()
            .await
            .expect("disconnect on owner runtime");
    });
}

#[tokio::test]
async fn cancelling_pooled_transaction_rolls_back_before_reuse() -> drizzle::Result<()> {
    let (db, TestSchema { users, .. }, _guard) = setup_pool().await;

    {
        let (inserted, ready) = tokio::sync::oneshot::channel();
        let transaction = db.transaction(TransactionConfig::default(), async |tx| {
            tx.insert(users)
                .value(
                    InsertUser::new("cancelled", true, Role::Member, vec![], 0, 0.0)
                        .with_note(None::<String>),
                )
                .execute()
                .await?;
            let _ = inserted.send(());
            std::future::pending::<drizzle::Result<()>>().await
        });
        tokio::pin!(transaction);
        tokio::select! {
            result = &mut transaction => panic!("transaction unexpectedly completed: {result:?}"),
            result = ready => result.expect("transaction body reached cancellation point"),
        }
    }

    // The pool has max=1, so this checkout waits until the recycler rolls the
    // cancelled transaction back and makes that same connection safe.
    let count: i64 = db.select(count(users.id)).from(users).get().await?;
    assert_eq!(count, 0);

    db.disconnect().await?;
    drizzle::Result::Ok(())
}

#[tokio::test]
async fn prepared_queries_execute_through_one_pool_checkout() -> drizzle::Result<()> {
    let (db, schema, _guard) = setup_pool().await;
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Member, vec![], 0, 0.0).with_note(None::<String>),
            InsertUser::new("Bob", true, Role::Member, vec![], 0, 0.0).with_note(None::<String>),
        ])
        .execute()
        .await?;

    let name = users.name.placeholder("name");
    let prepared = db
        .select(())
        .from(users)
        .r#where(eq(users.name, name))
        .prepare()
        .into_owned();
    let alice: SelectUser = prepared
        .get(db.conn(), [name.bind("Alice")])
        .await?
        .expect("a row");
    assert_eq!(alice.name, "Alice");

    db.disconnect().await?;
    Ok(())
}

#[tokio::test]
async fn pooled_introspection_and_push_work() -> drizzle::Result<()> {
    let (db, schema, _guard) = setup_pool().await;

    db.execute(SQL::raw("DROP TABLE test_posts")).await?;
    db.push(&schema).await?;

    let Snapshot::MySQL(snapshot) = db.introspect().await? else {
        panic!("MySQL pooled introspection returned another dialect");
    };
    let ddl = drizzle::migrations::mysql::MySQLDDL::try_from_entities(snapshot.ddl)
        .expect("pooled introspection returns a valid MySQL snapshot");
    assert!(ddl.tables.one(None, "test_users").is_some());
    assert!(ddl.tables.one(None, "test_posts").is_some());
    db.push(&schema).await?;

    db.disconnect().await?;
    Ok(())
}

#[tokio::test]
async fn disconnect_closes_every_pool_clone() -> drizzle::Result<()> {
    let (db, _, _guard) = setup_pool().await;
    let observer = db.conn().clone();
    db.disconnect().await?;
    assert!(matches!(
        observer.get_conn().await,
        Err(mysql_async::Error::Driver(
            mysql_async::DriverError::PoolDisconnected
        ))
    ));
    Ok(())
}

#[tokio::test]
async fn pooled_migrations_use_one_checkout() -> drizzle::Result<()> {
    let (db, _, _guard) = setup_pool().await;
    let tracking = Tracking::MYSQL.table("__drizzle_pool_migrations");

    let migrations = [Migration::with_hash(
        "20260827000003_mysql_pool_migration",
        "mysql-pool-migration",
        1_787_788_800_003,
        vec![
            "CREATE TABLE `mysql_pool_migration` (`id` INT PRIMARY KEY)".to_owned(),
            "INSERT INTO `mysql_pool_migration` (`id`) VALUES (1)".to_owned(),
        ],
    )];

    let outcome = db.migrate(&migrations, tracking.clone()).await?;
    assert_eq!(
        outcome.applied_tags(),
        ["20260827000003_mysql_pool_migration"]
    );
    let id: i64 = db
        .get(SQL::raw("SELECT `id` FROM `mysql_pool_migration`"))
        .await?
        .expect("a row");
    assert_eq!(id, 1);
    assert!(
        db.migrate(&migrations, tracking.clone())
            .await?
            .is_up_to_date()
    );

    db.disconnect().await?;
    Ok(())
}
