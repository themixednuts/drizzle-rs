//! PostgreSQL condition expression tests

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use drizzle::core::expr::*;
use drizzle::postgres::prelude::*;

#[derive(PostgresEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mood {
    #[default]
    Calm,
    Tense,
}

#[PostgresTable]
struct Reading {
    #[column(primary)]
    id: i64,
    #[column(enum)]
    mood: Mood,
    level: f64,
    note: Option<String>,
    count: Option<i32>,
    tags: Vec<String>,
}

/// Two booleans in one tuple are a conjunction, not a row value.
#[test]
fn a_tuple_of_booleans_is_a_conjunction() {
    #[PostgresTable]
    struct Switch {
        on: bool,
        wired: bool,
    }

    let switch = Switch::new();
    let sql = drizzle::postgres::builder::QueryBuilder::new::<ReadingSchema>()
        .select(switch.on)
        .from(switch)
        .r#where((switch.on, switch.wired))
        .to_sql()
        .sql();
    assert!(
        sql.ends_with(r#"WHERE ("switch"."on" AND "switch"."wired")"#),
        "{sql}"
    );
}

#[derive(PostgresSchema)]
struct ReadingSchema {
    mood: Mood,
    reading: Reading,
}

/// A value the server types (an enum label, a `NULL`, an array) must not make
/// it guess the type of the values beside it: it read an `i32` as the
/// column's `bigint`, and an `i64` as a `double precision`.
#[drizzle::test]
fn each_parameter_keeps_its_own_type(db: &mut TestDb<ReadingSchema>) {
    let ReadingSchema { reading, .. } = schema;
    db.insert(reading)
        .values([InsertReading::new(
            1i64,
            Mood::Calm,
            1.5,
            vec!["x".to_string()],
        )])
        .execute();

    let ids: Vec<i64> = db
        .select(reading.id)
        .from(reading)
        .r#where(and(eq(reading.mood, Mood::Calm), eq(reading.id, 1i32)))
        .all();
    assert_eq!(ids, [1]);

    let deleted = db
        .delete(reading)
        .r#where(and(eq(reading.mood, Mood::Calm), gt(reading.level, 100i64)))
        .execute();
    assert_eq!(deleted, 0);

    db.update(reading)
        .set(
            UpdateReading::default()
                .with_mood(Mood::Tense)
                .with_tags(vec!["a".to_string(), "b".to_string()])
                .with_note("kept"),
        )
        .r#where(eq(reading.id, 1i32))
        .execute();

    let rows: Vec<SelectReading> = db.select(()).from(reading).all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mood, Mood::Tense);
    assert_eq!(rows[0].tags, ["a", "b"]);
    assert_eq!(rows[0].note.as_deref(), Some("kept"));
}

/// One SQL text runs with a different set of `NULL`s each time, so its cached
/// statement is reused with parameters it was not prepared for.
#[drizzle::test]
fn any_null_pattern_binds(db: &mut TestDb<ReadingSchema>) {
    let ReadingSchema { reading, .. } = schema;
    let patterns = [
        (None, None),
        (Some("a"), None),
        (None, Some(7)),
        (Some("b"), Some(8)),
        (None, None),
    ];
    for (id, (note, count)) in (1i64..).zip(patterns) {
        let row = InsertReading::new(id, Mood::Calm, 0.5, Vec::<String>::new());
        db.insert(reading)
            .values([row.with_note(note.map(str::to_string)).with_count(count)])
            .execute();
    }
    let rows: Vec<SelectReading> = db.select(()).from(reading).order_by(reading.id).all();
    let stored: Vec<_> = rows
        .iter()
        .map(|row| (row.note.as_deref(), row.count))
        .collect();
    assert_eq!(stored, patterns);
}
