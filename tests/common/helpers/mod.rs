//! What `#[drizzle::test]` and the suites need from each driver.
//!
//! `{driver}_setup::setup_db::<Schema>()` makes a database of the test's own
//! with the tables of its schema and returns it as a [`TestDb`].

mod report;
pub use report::*;

mod test_db;
pub use test_db::*;

#[cfg(any(feature = "rusqlite", feature = "libsql", feature = "turso"))]
mod sqlite;
#[cfg(any(feature = "rusqlite", feature = "libsql", feature = "turso"))]
pub use sqlite::*;

#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
mod postgres;
#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
pub use postgres::*;

#[cfg(any(feature = "mysql-sync", feature = "mysql-async"))]
mod mysql;
#[cfg(any(feature = "mysql-sync", feature = "mysql-async"))]
pub use mysql::*;

/// The number of rows a statement changed. `SQLite` drivers return `usize` and
/// `PostgreSQL`'s `u64`; `MySQL`'s results have a method of this name, which is
/// called instead.
pub trait AffectedRows {
    fn affected_rows(&self) -> u64;
}

impl AffectedRows for usize {
    fn affected_rows(&self) -> u64 {
        *self as u64
    }
}

impl AffectedRows for u64 {
    fn affected_rows(&self) -> u64 {
        *self
    }
}

/// The SQL without what the dialects write differently, for the assertions
/// that they share: without quotes and spaces, and with `?` for `$1`. For
/// example `WHERE(users.id>?ANDusers.name=?)`.
pub fn sql_shape(sql: &str) -> String {
    let mut shape = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' | '`' => {}
            '$' if chars.peek().is_some_and(char::is_ascii_digit) => {
                while chars.next_if(char::is_ascii_digit).is_some() {}
                shape.push('?');
            }
            c if c.is_whitespace() => {}
            c => shape.push(c),
        }
    }
    shape
}
