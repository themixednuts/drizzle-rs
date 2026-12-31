//! `PostgresFromRow` also implements `TryFrom` for the row of the driver.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use drizzle::postgres::prelude::*;

#[PostgresTable(name = "users")]
struct Users {
    #[column(serial, primary)]
    id: i32,
    name: String,
}

#[cfg(feature = "tokio-postgres")]
#[allow(dead_code)]
#[derive(PostgresFromRow, Debug)]
struct UserRow {
    id: i32,
    name: String,
}

#[cfg(feature = "tokio-postgres")]
fn assert_tokio_fromrow<T>()
where
    for<'a> T: TryFrom<&'a tokio_postgres::Row>,
{
}

#[cfg(feature = "tokio-postgres")]
#[test]
fn tokio_postgres_fromrow_compiles() {
    let _ = Users::default();
    assert_tokio_fromrow::<UserRow>();
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
}

#[derive(Debug, PartialEq, PostgresFromRow)]
#[from(Users)]
struct Renamed {
    id: i32,
    #[column(Users::name)]
    label: String,
}

/// Raw SQL can select the columns in any order.
#[drizzle::test]
fn a_raw_query_reads_the_fields_by_name(db: &mut TestDb<Schema>) {
    let rows: Vec<Renamed> = db.all(SQL::raw("SELECT 'Ada' AS label, 1 AS id"));
    let label = "Ada".to_string();
    assert_eq!(rows, [Renamed { id: 1, label }]);
}
