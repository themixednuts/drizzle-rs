#![cfg(any(
    feature = "rusqlite",
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "mysql-sync",
    feature = "mysql-async",
))]

mod parity;

#[cfg(feature = "rusqlite")]
mod sqlite {
    use super::parity::SQLite;

    crate::parity::shared_dialect_contract!(SQLite);
    crate::parity::shared_live_driver_contract!(SQLite);
    crate::parity::shared_non_postgres_contract!(SQLite);
}

#[cfg(feature = "postgres-sync")]
mod postgres_dialect {
    use super::parity::PostgresSync;

    crate::parity::shared_dialect_contract!(PostgresSync);
}

#[cfg(all(not(feature = "postgres-sync"), feature = "tokio-postgres"))]
mod postgres_dialect {
    use super::parity::PostgresAsync;

    crate::parity::shared_dialect_contract!(PostgresAsync);
}

#[cfg(feature = "postgres-sync")]
mod postgres_sync {
    use super::parity::PostgresSync;

    crate::parity::shared_live_driver_contract!(PostgresSync);
}

#[cfg(feature = "tokio-postgres")]
mod postgres_async {
    use super::parity::PostgresAsync;

    crate::parity::shared_live_driver_contract!(PostgresAsync);
}

#[cfg(feature = "mysql-sync")]
mod mysql_dialect {
    use super::parity::MySQLSync;

    crate::parity::shared_dialect_contract!(MySQLSync);
    crate::parity::shared_non_postgres_contract!(MySQLSync);
}

#[cfg(all(not(feature = "mysql-sync"), feature = "mysql-async"))]
mod mysql_dialect {
    use super::parity::MySQLAsync;

    crate::parity::shared_dialect_contract!(MySQLAsync);
    crate::parity::shared_non_postgres_contract!(MySQLAsync);
}

#[cfg(feature = "mysql-sync")]
mod mysql_sync {
    use super::parity::MySQLSync;

    crate::parity::shared_live_driver_contract!(MySQLSync);
}

#[cfg(feature = "mysql-async")]
mod mysql_async {
    use super::parity::MySQLAsync;

    crate::parity::shared_live_driver_contract!(MySQLAsync);
}

#[cfg(any(feature = "mysql-sync", feature = "mysql-async"))]
#[path = "parity/mysql_specific.rs"]
mod mysql_specific;
