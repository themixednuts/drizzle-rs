#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::sqlite::prelude::*;

#[SQLiteTable(NAME = "narrow_integers")]
struct NarrowInteger {
    #[column(PRIMARY)]
    id: i32,
    short: i16,
    tiny: i8,
    bytes: Vec<u8>,
}

#[derive(SQLiteSchema)]
struct NarrowIntegerSchema {
    rows: NarrowInteger,
}

#[derive(SQLiteFromRow, Debug, PartialEq)]
struct NarrowRow {
    id: i32,
    short: i16,
    tiny: i8,
    bytes: Vec<u8>,
}

#[drizzle::test]
fn narrow_integers_decode_in_row_structs(db: &mut TestDb<NarrowIntegerSchema>) {
    let NarrowIntegerSchema { rows } = schema;
    db.insert(rows)
        .values([InsertNarrowInteger::new(i16::MIN, i8::MAX, [1, 2])])
        .execute();
    let row: Option<NarrowRow> = db.select(()).from(rows).get();
    assert_eq!(
        row,
        Some(NarrowRow {
            id: 1,
            short: i16::MIN,
            tiny: i8::MAX,
            bytes: vec![1, 2],
        })
    );
}

#[derive(SQLiteFromRow, Debug, PartialEq)]
#[from(NarrowInteger)]
struct Renamed {
    id: i32,
    #[column(NarrowInteger::bytes)]
    data: Vec<u8>,
}

/// Raw SQL can select the columns in any order, and undecoded.
#[drizzle::test]
fn a_raw_query_reads_the_fields_by_name(db: &mut TestDb<NarrowIntegerSchema>) {
    let query = "SELECT x'0102' AS data, 1 AS id";
    let rows: Vec<drizzle::sqlite::row::SQLiteRow> = db.all(SQL::raw(query));
    assert_eq!(rows[0].get::<i64>(1)?, 1);
    // Turso's rows have no names.
    if !rows[0].columns().is_empty() {
        let rows: Vec<Renamed> = db.all(SQL::raw(query));
        let data = vec![1, 2];
        assert_eq!(rows, [Renamed { id: 1, data }]);
    }
}
