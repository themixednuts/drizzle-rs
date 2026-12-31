use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::pragma::{self, Pragma};
use drizzle::sqlite::rusqlite::Drizzle;

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (mut db, ()) = Drizzle::<()>::new(conn);

    let _ = db.transaction(SQLiteTransactionType::Deferred, |tx| {
        // Reading works anywhere; SQLite ignores this change in a transaction.
        tx.pragma(pragma::FOREIGN_KEYS.get())?;
        tx.pragma(pragma::FOREIGN_KEYS.set(true))?;
        // The untyped form may be one of those too.
        tx.pragma(Pragma::ForeignKeys(true))?;
        Ok(())
    });
}
