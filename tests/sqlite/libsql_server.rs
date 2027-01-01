//! The libsql driver on databases that a server holds.
//!
//! `just test::libsql-server` starts the server and runs these.

#![cfg(feature = "libsql")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use crate::common::helpers::TempFile;
use crate::common::schema::sqlite::{InsertSimple, Simple, SimpleSchema, UpdateSimple};
use drizzle::core::SQLColumn;
use drizzle::core::expr::{eq, gte, or};
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::libsql::Drizzle;
use drizzle::sqlite::prelude::{SQL, SQLiteValue};
use drizzle_core::param::ParamBind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn server() -> String {
    std::env::var("DRIZZLE_LIBSQL_URL").expect("DRIZZLE_LIBSQL_URL names a test server")
}

/// Counts the requests on their way to the server.
#[derive(Clone, Default)]
struct Requests(Arc<AtomicUsize>);

impl Requests {
    /// The requests since the last call.
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::Relaxed)
    }

    /// Forwards a port of its own to the server and returns its address.
    async fn forward(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let requests = self.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(requests.clone().relay(client));
            }
        });
        format!("http://{address}")
    }

    async fn relay(self, client: TcpStream) {
        let address = server().replace("http://", "");
        let server = TcpStream::connect(address).await.expect("server");
        let (mut from_client, mut to_client) = client.into_split();
        let (mut from_server, mut to_server) = server.into_split();
        tokio::spawn(async move { tokio::io::copy(&mut from_server, &mut to_client).await });
        let mut buffer = vec![0; 1 << 16];
        while let Ok(read @ 1..) = from_client.read(&mut buffer).await {
            let requests = buffer[..read]
                .windows(b"POST /".len())
                .filter(|bytes| bytes == b"POST /")
                .count();
            self.0.fetch_add(requests, Ordering::Relaxed);
            if to_server.write_all(&buffer[..read]).await.is_err() {
                break;
            }
        }
    }
}

/// A connection to the server, whose `simple` table holds `one`, `two` and
/// `three`.
async fn remote(url: String) -> (Drizzle<SimpleSchema>, Simple) {
    let conn = libsql::Builder::new_remote(url, String::new())
        .build()
        .await
        .expect("database")
        .connect()
        .expect("connection");
    conn.execute("DROP TABLE IF EXISTS simple", ())
        .await
        .expect("drop");
    let (db, SimpleSchema { simple }) = Drizzle::new(conn);
    db.create().await.expect("create");
    db.insert(simple)
        .values([
            InsertSimple::new("one"),
            InsertSimple::new("two"),
            InsertSimple::new("three"),
        ])
        .execute()
        .await
        .expect("insert");
    (db, simple)
}

/// An embedded replica of the same table.
async fn replica(file: &TempFile) -> (Drizzle<SimpleSchema>, Simple) {
    remote(server()).await;
    let database = libsql::Builder::new_remote_replica(file.path(), server(), String::new())
        .build()
        .await
        .expect("replica");
    database.sync().await.expect("sync");
    let (db, SimpleSchema { simple }) = Drizzle::new(database.connect().expect("connection"));
    (db, simple)
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn a_repeated_query_takes_one_request() -> drizzle::Result<()> {
    let requests = Requests::default();
    let (db, simple) = remote(requests.forward().await).await;
    requests.take();

    let id = simple.id.placeholder("id");
    let name = simple.name.placeholder("name");
    let find = db
        .select(simple.name)
        .from(simple)
        .r#where(eq(simple.id, id))
        .prepare();
    let rename = db
        .update(simple)
        .set(UpdateSimple::default().with_name(name))
        .r#where(eq(simple.id, id))
        .prepare();

    for (wanted, compiles) in [("a", 1), ("b", 0), ("c", 0)] {
        rename.execute(&db, [name.bind(wanted), id.bind(1)]).await?;
        assert_eq!(requests.take(), 1);
        let found: Vec<String> = find.all(&db, [id.bind(1)]).await?;
        assert_eq!(found, [wanted]);
        assert_eq!(requests.take(), 1 + compiles);
    }
    db.transaction(SQLiteTransactionType::Deferred, async |tx| {
        requests.take();
        tx.execute(drizzle::sql!("CREATE TABLE IF NOT EXISTS other (id)"))
            .await?;
        assert_eq!(requests.take(), 1);
        for (wanted, compiles) in [("d", 1), ("e", 0), ("f", 0)] {
            rename.execute(tx, [name.bind(wanted), id.bind(1)]).await?;
            assert_eq!(requests.take(), 1);
            let found: Option<String> = find.get(tx, [id.bind(1)]).await?;
            assert_eq!(found.as_deref(), Some(wanted));
            assert_eq!(requests.take(), 1 + compiles);
        }
        Ok(())
    })
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn placeholders_reach_a_server_by_name() -> drizzle::Result<()> {
    let (db, simple) = remote(server()).await;
    let name = simple.name.placeholder("name");
    let id = simple.id.placeholder("id");
    let find = db
        .select(simple.id)
        .from(simple)
        .r#where(or(
            eq(simple.name, name),
            or(eq(simple.id, id), eq(simple.name, name)),
        ))
        .prepare();
    // The server takes no names, so the driver sends positions.
    assert!(
        find.sql()
            .ends_with(r#"("simple"."name" = ? OR ("simple"."id" = ? OR "simple"."name" = ?1))"#)
    );
    let found: Vec<i32> = find.all(&db, [id.bind(3), name.bind("one")]).await?;
    assert_eq!(found, [1, 3]);
    let found: Vec<i32> = find.all(db.conn(), [name.bind("two"), id.bind(3)]).await?;
    assert_eq!(found, [2, 3]);

    // Values bound before the query runs keep their names too.
    let bound = |query: SQL<'static, SQLiteValue<'static>>| {
        let two: ParamBind<'static, SQLiteValue<'static>> = name.bind("two");
        query.bind([two])
    };
    let find = || {
        bound(drizzle::sql!(
            "SELECT id FROM simple WHERE name = {name} OR name = {name}"
        ))
    };
    let found: Vec<(i32,)> = db.all(find()).await?;
    assert_eq!(found, [(2,)]);
    let found: Option<(i32,)> = db.get(find()).await?;
    assert_eq!(found, Some((2,)));
    let mut rows = db.rows::<_, (i32,)>(find()).await?;
    assert_eq!(rows.next().await?, Some((2,)));
    drop(rows);
    let changed = db
        .execute(bound(drizzle::sql!(
            "UPDATE simple SET name = {name} WHERE name = {name}"
        )))
        .await?;
    assert_eq!(changed, 1);
    Ok(())
}

/// A change without `RETURNING` that is not sent as text, so its statement is
/// kept.
async fn rename_all(db: &Drizzle<SimpleSchema>, name: &'static str) -> drizzle::Result<u64> {
    db.execute(drizzle::sql!(
        "WITH new(name) AS (SELECT {name}) UPDATE simple SET name = (SELECT name FROM new)"
    ))
    .await
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn a_kept_statement_does_not_end_a_hand_written_transaction() -> drizzle::Result<()> {
    let file = TempFile::new();
    for (db, simple) in [remote(server()).await, replica(&file).await] {
        rename_all(&db, "before").await?;
        for _ in 0..2 {
            db.execute(drizzle::sql!("BEGIN")).await?;
            rename_all(&db, "lost").await?;
            rename_all(&db, "lost").await?;
            let names: Vec<String> = db.select(simple.name).from(simple).all().await?;
            assert_eq!(names, ["lost", "lost", "lost"]);
            db.execute(drizzle::sql!("ROLLBACK")).await?;
        }
        let first: Option<String> = db.select(simple.name).from(simple).get().await?;
        assert_ne!(first.as_deref(), Some("lost"));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn a_replica_reads_with_the_values_of_each_run() -> drizzle::Result<()> {
    let file = TempFile::new();
    let (db, simple) = replica(&file).await;
    let id = simple.id.placeholder("id");
    let find = db
        .select(simple.name)
        .from(simple)
        .r#where(eq(simple.id, id))
        .prepare();
    for (number, name) in [(1, "one"), (2, "two"), (3, "three")] {
        let found: Vec<String> = db
            .select(simple.name)
            .from(simple)
            .r#where(eq(simple.id, number))
            .all()
            .await?;
        assert_eq!(found, [name]);
        let found: Vec<String> = find.all(&db, [id.bind(number)]).await?;
        assert_eq!(found, [name]);
        // Leaves the other rows unread.
        let first: Option<i32> = db
            .select(simple.id)
            .from(simple)
            .r#where(gte(simple.id, 1))
            .get()
            .await?;
        assert_eq!(first, Some(1));
    }
    db.transaction(SQLiteTransactionType::Deferred, async |tx| {
        for (number, name) in [(1, "one"), (2, "two")] {
            let found: Vec<String> = find.all(tx, [id.bind(number)]).await?;
            assert_eq!(found, [name]);
        }
        Ok(())
    })
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn a_replica_keeps_the_settings_of_its_connection() -> drizzle::Result<()> {
    let file = TempFile::new();
    let (db, simple) = replica(&file).await;
    db.conn().set_reserved_bytes(28)?;
    let _: Vec<String> = db.select(simple.name).from(simple).all().await?;
    assert_eq!(db.conn().get_reserved_bytes()?, 28);
    Ok(())
}

#[tokio::test]
#[ignore = "needs a libsql server"]
async fn a_replica_changes_between_kinds_of_transaction() -> drizzle::Result<()> {
    let file = TempFile::new();
    let (db, simple) = replica(&file).await;
    for _ in 0..2 {
        for begin in ["BEGIN", "BEGIN READONLY"] {
            db.execute(drizzle::sqlite::builder::SQL::raw(begin))
                .await?;
            let names: Vec<String> = db.select(simple.name).from(simple).all().await?;
            assert_eq!(names, ["one", "two", "three"]);
            db.execute(drizzle::sql!("COMMIT")).await?;
        }
    }
    Ok(())
}
