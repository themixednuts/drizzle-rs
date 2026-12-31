//! Keeps compiled statements for the next run.

use std::{
    ffi::OsStr,
    future::{Future as _, poll_fn},
    pin::pin,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

use libsql::{Connection, Error, Statement};

/// How many statements a cache keeps, as many as rusqlite's.
const CAPACITY: usize = 16;

/// Where the statements of a connection run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Database {
    /// In this process.
    Local,
    /// On a server, which also compiles them.
    Remote,
    /// Reads on a local copy, changes on a server.
    Replica,
}

impl Database {
    /// The kind of database behind `conn`, which libsql has no method for.
    fn of(conn: &Connection) -> Self {
        // Only a local connection looks at the path, and refuses one that is
        // not UTF-8 before SQLite sees it.
        if !matches!(
            conn.load_extension(not_utf8(), None),
            Err(Error::LoadExtensionNotSupported)
        ) {
            Self::Local
        } else if let Ok(bytes) = conn.get_reserved_bytes() {
            // A setting of the local copy, which reading it sets to 0.
            let _ = conn.set_reserved_bytes(bytes);
            Self::Replica
        } else {
            Self::Remote
        }
    }
}

/// A path that is not UTF-8.
#[cfg(unix)]
fn not_utf8() -> &'static OsStr {
    std::os::unix::ffi::OsStrExt::from_bytes(b"\xff")
}

/// A path that is not UTF-8.
#[cfg(windows)]
fn not_utf8() -> std::ffi::OsString {
    std::os::windows::ffi::OsStringExt::from_wide(&[0xd800])
}

/// A compiled statement, outside the cache while it runs.
pub struct CachedStatement {
    /// The statement's SQL, if it can be reused.
    sql: Option<Box<str>>,
    pub(super) statement: Statement,
}

/// The statements compiled on one connection, the last used at the end.
///
/// A statement runs on the connection that compiled it. A transaction can have
/// a connection of its own, so it has a cache of its own, from
/// [`for_transaction`](Self::for_transaction).
#[derive(Default)]
pub struct LibSQLStatementCache {
    database: OnceLock<Database>,
    in_transaction: bool,
    statements: Mutex<Vec<CachedStatement>>,
}

impl LibSQLStatementCache {
    /// An empty cache for a transaction on the same database.
    pub(super) fn for_transaction(&self) -> Self {
        Self {
            in_transaction: true,
            ..self.clone()
        }
    }

    /// The cached statement for `sql`, or a new one.
    ///
    /// It is out of the cache while in use, and only a run that succeeds
    /// stores it back, so a failed statement is never reused.
    pub(super) async fn take(
        &self,
        conn: &Connection,
        sql: &str,
    ) -> libsql::Result<CachedStatement> {
        let local = self.database(conn) == Database::Local;
        let settled = self.is_settled(conn);
        if settled && let Some(cached) = self.find(sql) {
            return Ok(cached);
        }

        let mut prepare = pin!(conn.prepare(sql));
        let mut waited = false;
        let statement = poll_fn(|cx| {
            let statement = prepare.as_mut().poll(cx);
            waited |= statement.is_pending();
            statement
        })
        .await?;
        // A replica compiles its reads here, without waiting for the server,
        // and libsql cannot reset those: they would run again with their old
        // values.
        let reusable = settled && (local || waited);
        Ok(CachedStatement {
            sql: reusable.then(|| sql.into()),
            statement,
        })
    }

    /// Keeps `cached` for reuse, reset first: a statement left mid-step
    /// (after `get()` read one row) holds the connection's read transaction
    /// open, which can serve later reads a stale snapshot and blocks WAL
    /// checkpoints until the statement is reused or evicted.
    pub(super) fn store(&self, conn: &Connection, cached: CachedStatement) {
        // `BEGIN` and `COMMIT` settle something new.
        if cached.sql.is_none() || !self.is_settled(conn) {
            return;
        }
        cached.statement.reset();
        let mut statements = self.lock();
        // Two queries that ran at the same time each compiled the statement.
        if statements.iter().any(|kept| kept.sql == cached.sql) {
            return;
        }
        if statements.len() == CAPACITY {
            statements.remove(0);
        }
        statements.push(cached);
    }

    /// Whether a change is best sent as text: its server compiles it there,
    /// and compiling it first would be a request of its own.
    ///
    /// A replica's handle repeats a change with one request only when it keeps
    /// the statement.
    pub(super) fn sends_changes(&self, conn: &Connection) -> bool {
        match self.database(conn) {
            Database::Local => false,
            Database::Remote => true,
            Database::Replica => self.in_transaction,
        }
    }

    /// Whether statements of this cache mean the same on `conn` right now.
    ///
    /// Without a local database, libsql decides when it compiles a statement
    /// where it runs and whether it ends the server's transaction. That is
    /// wrong once the handle enters or leaves a hand-written transaction.
    fn is_settled(&self, conn: &Connection) -> bool {
        self.database(conn) == Database::Local || conn.is_autocommit() != self.in_transaction
    }

    fn database(&self, conn: &Connection) -> Database {
        *self.database.get_or_init(|| Database::of(conn))
    }

    fn find(&self, sql: &str) -> Option<CachedStatement> {
        let mut statements = self.lock();
        let index = statements
            .iter()
            .rposition(|kept| kept.sql.as_deref() == Some(sql))?;
        Some(statements.remove(index))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<CachedStatement>> {
        self.statements
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A clone is empty.
impl Clone for LibSQLStatementCache {
    fn clone(&self) -> Self {
        Self {
            database: self.database.clone(),
            in_transaction: self.in_transaction,
            statements: Mutex::default(),
        }
    }
}

impl core::fmt::Debug for LibSQLStatementCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LibSQLStatementCache")
            .finish_non_exhaustive()
    }
}
