#![cfg(all(
    any(feature = "rusqlite", feature = "turso", feature = "libsql"),
    feature = "query"
))]

//! Relational Query API on SQLite: every scenario is shared.

use drizzle::core::asc;
use drizzle::core::expr::eq;
use drizzle::sqlite::prelude::*;

crate::common::query::shared_relational_query_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    drizzle::sqlite::types::Integer,
    drizzle::sqlite::connection::SQLiteTransactionType::Deferred
);
crate::common::query::shared_view_query_suite!(sqlite, SQLiteTable, SQLiteView, SQLiteSchema);
crate::common::relational::shared_relational_api_suite!(
    sqlite,
    SQLiteTable,
    SQLiteView,
    SQLiteSchema,
    drizzle::sqlite::types::Integer,
    drizzle::sqlite::connection::SQLiteTransactionType::Deferred
);
crate::common::query::shared_relation_key_suite!(sqlite, SQLiteTable, SQLiteSchema);

#[SQLiteTable]
struct Reading {
    #[column(primary)]
    id: i32,
    value: f64,
}

#[SQLiteTable]
struct ReadingNote {
    #[column(primary)]
    id: i32,
    #[column(references = Reading::id)]
    reading_id: i32,
}

#[derive(SQLiteSchema)]
struct ReadingSchema {
    readings: Reading,
    notes: ReadingNote,
}

/// JSON has no infinity, and SQLite writes a number for it that is none.
#[drizzle::test]
fn relations_read_an_infinite_real(db: &mut TestDb<ReadingSchema>) {
    let ReadingSchema { readings, notes } = schema;
    let values = [f64::INFINITY, f64::NEG_INFINITY];
    db.insert(readings)
        .values(
            (1..)
                .zip(values)
                .map(|(id, value)| InsertReading::new(value).with_id(id)),
        )
        .execute();
    db.insert(notes)
        .values((1..=2).map(|id| InsertReadingNote::new(id).with_id(id)))
        .execute();
    let rows = db
        .query(notes)
        .with(notes.reading())
        .order_by(asc(notes.id))
        .find_many();
    let read: Vec<f64> = rows.iter().map(|row| row.reading.value).collect();
    assert_eq!(read, values);
}
