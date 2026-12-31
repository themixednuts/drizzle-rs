use tokio::sync::{Mutex, MutexGuard};

use super::TestDb;

/// The test database, which only one test uses at a time: the test user may
/// not make others.
static DATABASE: Mutex<()> = Mutex::const_new(());

pub type DatabaseGuard = MutexGuard<'static, ()>;

/// Lists the statements that drop everything in the database.
const DROP_ALL: &str = "SELECT CONCAT('DROP ', IF(TABLE_TYPE = 'VIEW', 'VIEW', 'TABLE'), ' `', TABLE_NAME, '`') \
     FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() \
     UNION ALL SELECT CONCAT('DROP ', ROUTINE_TYPE, ' `', ROUTINE_NAME, '`') \
     FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = DATABASE()";

/// The test server: `DRIZZLE_MYSQL_URL`, or the container that `just mysql-up`
/// starts.
///
/// Everything in its database is dropped, so its name has to end in `_test`.
fn mysql_url() -> String {
    let url = std::env::var("DRIZZLE_MYSQL_URL")
        .unwrap_or_else(|_| "mysql://drizzle:drizzle@127.0.0.1:3307/drizzle_test".to_owned());
    let without_options = url.split('?').next().unwrap_or_default();
    assert!(
        without_options.ends_with("_test"),
        "the tests drop everything in their database, so its name has to end in `_test`"
    );
    url
}

#[cfg(feature = "mysql-sync")]
pub mod mysql_sync_setup {
    use ::mysql::{Conn, Opts, prelude::Queryable as _};
    use drizzle::mysql::mysql_sync::Drizzle;

    use super::*;

    pub fn options() -> Opts {
        Opts::from_url(&mysql_url()).expect("a valid DRIZZLE_MYSQL_URL")
    }

    pub fn connect() -> Conn {
        Conn::new(options())
            .unwrap_or_else(|error| panic!("connect to MySQL (`just mysql-up`): {error}"))
    }

    /// The database for this test, with nothing in it.
    pub fn empty_database() -> DatabaseGuard {
        let guard = DATABASE.blocking_lock();
        drop_all(&mut connect());
        guard
    }

    pub fn drop_all(connection: &mut Conn) {
        let statements: Vec<String> = connection.query(DROP_ALL).expect("list the tables");
        connection
            .query_drop("SET FOREIGN_KEY_CHECKS = 0")
            .expect("disable foreign keys");
        for sql in statements {
            connection.query_drop(&sql).expect("drop what a test left");
        }
        connection
            .query_drop("SET FOREIGN_KEY_CHECKS = 1")
            .expect("enable foreign keys");
    }

    pub fn setup_db<S: drizzle::migrations::Schema + Copy>()
    -> (TestDb<Drizzle<Conn, S>, DatabaseGuard>, S) {
        let guard = empty_database();
        let ddl = S::default().create_statements().expect("schema statements");
        let (mut db, schema) = Drizzle::new(connect());
        db.create()
            .unwrap_or_else(|error| panic!("create the schema: {error}\n{ddl:#?}"));
        (TestDb::new(db, guard, "mysql-sync", ddl), schema)
    }
}

#[cfg(feature = "mysql-async")]
pub mod mysql_async_setup {
    use ::mysql_async::{Conn, Opts, prelude::Queryable as _};
    use drizzle::mysql::mysql_async::Drizzle;

    use super::*;

    pub fn options() -> Opts {
        Opts::from_url(&mysql_url()).expect("a valid DRIZZLE_MYSQL_URL")
    }

    pub async fn connect() -> Conn {
        Conn::new(options())
            .await
            .unwrap_or_else(|error| panic!("connect to MySQL (`just mysql-up`): {error}"))
    }

    /// The database for this test, with nothing in it.
    pub async fn empty_database() -> DatabaseGuard {
        let guard = DATABASE.lock().await;
        let mut connection = connect().await;
        let statements: Vec<String> = connection.query(DROP_ALL).await.expect("list the tables");
        connection
            .query_drop("SET FOREIGN_KEY_CHECKS = 0")
            .await
            .expect("disable foreign keys");
        for sql in statements {
            connection
                .query_drop(&sql)
                .await
                .expect("drop what a test left");
        }
        guard
    }

    pub async fn setup_db<S: drizzle::migrations::Schema + Copy>()
    -> (TestDb<Drizzle<Conn, S>, DatabaseGuard>, S) {
        let guard = empty_database().await;
        let ddl = S::default().create_statements().expect("schema statements");
        let (mut db, schema) = Drizzle::new(connect().await);
        db.create()
            .await
            .unwrap_or_else(|error| panic!("create the schema: {error}\n{ddl:#?}"));
        (TestDb::new(db, guard, "mysql-async", ddl), schema)
    }
}
