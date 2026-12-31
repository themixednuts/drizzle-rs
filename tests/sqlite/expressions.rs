//! SQLite-only expression functions, executed against the database.
//!
//! Portable functions run in `crate::common::expressions`; this file covers
//! the SQLite date/time functions, `GROUP_CONCAT`, `TYPEOF` and
//! `IFNULL` surface that only SQLite (and, for some, MySQL) provides.

#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::core::expr::{
    abs, alias, avg, cast, char_length, current_date, current_timestamp, date, datetime, eq,
    group_concat, gt, ifnull, instr, is_not_null, julianday, length, octet_length, random, round,
    sign, strftime, substr, sum, time, timediff, total, typeof_, unixepoch,
};
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::types::{Integer, Text};

#[SQLiteTable(NAME = "expression_rows")]
struct ExpressionRow {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    quantity: Option<i32>,
    /// ISO-8601 text; SQLite's date functions accept TEXT.
    occurred_at: String,
}

#[derive(SQLiteSchema)]
struct ExpressionSchema {
    rows: ExpressionRow,
}

#[drizzle::test]
fn ifnull_substitutes_null(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .values([
            InsertExpressionRow::new("alice", "2024-02-29 13:45:30").with_id(1),
            InsertExpressionRow::new("bob", "1970-01-02 00:00:00").with_id(2),
            InsertExpressionRow::new("carol", "2000-01-01 00:00:00").with_id(3),
        ])
        .execute();
    db.update(rows)
        .set(UpdateExpressionRow::default().with_quantity(7))
        .r#where(eq(rows.id, 1))
        .execute();

    let quantities: Vec<i32> = db
        .select(ifnull(rows.quantity, 0))
        .from(rows)
        .order_by(asc(rows.id))
        .all();
    assert_eq!(quantities, [7, 0, 0]);
}

#[drizzle::test]
fn group_concat_joins_group_members(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .values([
            InsertExpressionRow::new("alice", "2024-02-29 13:45:30").with_id(1),
            InsertExpressionRow::new("bob", "1970-01-02 00:00:00").with_id(2),
            InsertExpressionRow::new("carol", "2000-01-01 00:00:00").with_id(3),
        ])
        .execute();

    let joined: Option<String> = db
        .select(group_concat(rows.name))
        .from(rows)
        .r#where(eq(rows.id, 1))
        .get();
    assert_eq!(joined.as_deref(), Some("alice"));

    let all: Option<String> = db.select(group_concat(rows.name)).from(rows).get();
    let mut names: Vec<&str> = all.as_deref().unwrap().split(',').collect();
    names.sort_unstable();
    assert_eq!(names, ["alice", "bob", "carol"]);
}

#[drizzle::test]
fn typeof_reports_storage_class(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .values([
            InsertExpressionRow::new("alice", "2024-02-29 13:45:30").with_id(1),
            InsertExpressionRow::new("bob", "1970-01-02 00:00:00").with_id(2),
            InsertExpressionRow::new("carol", "2000-01-01 00:00:00").with_id(3),
        ])
        .execute();

    let classes: (String, String, String) = db
        .select((typeof_(rows.id), typeof_(rows.name), typeof_(rows.quantity)))
        .from(rows)
        .r#where(eq(rows.id, 2))
        .get()
        .expect("a row");
    assert_eq!(
        classes,
        (
            "integer".to_string(),
            "text".to_string(),
            "null".to_string()
        )
    );
}

#[drizzle::test]
fn date_functions_split_and_convert_timestamps(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .values([
            InsertExpressionRow::new("alice", "2024-02-29 13:45:30").with_id(1),
            InsertExpressionRow::new("bob", "1970-01-02 00:00:00").with_id(2),
            InsertExpressionRow::new("carol", "2000-01-01 00:00:00").with_id(3),
        ])
        .execute();

    let parts: (String, String, String) = db
        .select((
            date(rows.occurred_at),
            time(rows.occurred_at),
            datetime(rows.occurred_at),
        ))
        .from(rows)
        .r#where(eq(rows.id, 1))
        .get()
        .expect("a row");
    assert_eq!(
        parts,
        (
            "2024-02-29".to_string(),
            "13:45:30".to_string(),
            "2024-02-29 13:45:30".to_string()
        )
    );

    let julian: f64 = db
        .select(julianday(rows.occurred_at))
        .from(rows)
        .r#where(eq(rows.id, 3))
        .get()
        .expect("a row");
    assert_eq!(julian, 2_451_544.5);

    let epoch: i64 = db
        .select(unixepoch(rows.occurred_at))
        .from(rows)
        .r#where(eq(rows.id, 2))
        .get()
        .expect("a row");
    assert_eq!(epoch, 86_400);

    // Literal arguments are accepted wherever a temporal expression is.
    let today: String = db
        .select(date("now"))
        .from(rows)
        .r#where(is_not_null(rows.id))
        .get()
        .expect("a row");
    assert_eq!(today.len(), 10);
}

#[drizzle::test]
fn current_date_functions_return_text(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .value(InsertExpressionRow::new("alice", "2024-02-29 13:45:30"))
        .execute();

    let (today, now, year, difference): (String, String, String, String) = db
        .select((
            cast(current_date(), Text),
            cast(current_timestamp(), Text),
            strftime("%Y", current_date()),
            timediff(cast("2024-01-02", Text), cast("2024-01-01", Text)),
        ))
        .from(rows)
        .get()
        .expect("a row");
    assert_eq!((today.len(), now.len(), year.len()), (10, 19, 4));
    assert!(now.starts_with(&today) || now > today, "{now}");
    assert!(today.starts_with(&year));
    assert_eq!(difference, "+0000-00-01 00:00:00.000");
}

/// The Rust types SQLite's functions decode as; other dialects differ.
#[drizzle::test]
fn result_types_of_integer_functions(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    for (id, name) in [(-10, "Hello World"), (0, ""), (35, "é")] {
        db.insert(rows)
            .value(InsertExpressionRow::new(name, "").with_id(id))
            .execute();
    }

    let lengths: Vec<(i64, i64, i64, i64)> = db
        .select((
            length(rows.name),
            char_length(rows.name),
            octet_length(rows.name),
            instr(rows.name, "World"),
        ))
        .from(rows)
        .order_by(rows.id)
        .all();
    assert_eq!(lengths, [(11, 11, 11, 7), (0, 0, 0, 0), (1, 1, 2, 0)]);

    let computed: Vec<(i32, i32, i32)> = db
        .select((sign(rows.id), abs(rows.id), rows.id * 2))
        .from(rows)
        .order_by(rows.id)
        .all();
    assert_eq!(computed, [(-1, 10, -20), (0, 0, 0), (1, 35, 70)]);

    let sums: (Option<i32>, Option<f64>, f64) = db
        .select((sum(rows.id), avg(rows.quantity), total(rows.id)))
        .from(rows)
        .get();
    assert_eq!(sums, (Some(25), None, 25.0));
    let none: (Option<i32>, f64) = db
        .select((sum(rows.id), total(rows.id)))
        .from(rows)
        .r#where(gt(rows.id, 99))
        .get();
    assert_eq!(none, (None, 0.0));

    // Dividing by zero is NULL, so a quotient is optional.
    let quotients: Vec<(Option<i32>, Option<i32>, Option<f64>)> = db
        .select((rows.id / 0, rows.id % 0, round(rows.id / 10)))
        .from(rows)
        .order_by(rows.id)
        .all();
    assert_eq!(
        quotients,
        [
            (None, None, Some(-1.0)),
            (None, None, Some(0.0)),
            (None, None, Some(3.0))
        ]
    );

    let randoms: Vec<i64> = db.select(random()).from(rows).all();
    assert_eq!(randoms.len(), 3);
}

#[drizzle::test]
fn cast_and_substr_sql(db: &mut TestDb<ExpressionSchema>) {
    let ExpressionSchema { rows } = schema;
    assert_eq!(
        db.select(alias(cast(rows.id, Integer), "id_int"))
            .from(rows)
            .to_sql()
            .sql(),
        r#"SELECT CAST("expression_rows"."id" AS INTEGER) AS "id_int" FROM "expression_rows""#
    );
    // Without a length, SUBSTR has two arguments.
    assert_eq!(
        db.select(substr(rows.name, 7, ()))
            .from(rows)
            .to_sql()
            .sql(),
        r#"SELECT SUBSTR("expression_rows"."name", ?) FROM "expression_rows""#
    );
}

#[drizzle::test]
fn row_id_selects_filters_and_orders(db: &mut TestDb<ExpressionSchema>) {
    use drizzle::sqlite::expr::row_id;

    let ExpressionSchema { rows } = schema;
    for (id, name) in [(1, "zero"), (3, "first"), (9_007_199, "second")] {
        db.insert(rows)
            .value(InsertExpressionRow::new(name, "").with_id(id))
            .execute();
    }

    let query = db
        .select((row_id(), rows.name))
        .from(rows)
        .r#where(gt(row_id(), 1))
        .order_by(desc(row_id()));
    assert_eq!(
        query.to_sql().sql(),
        r#"SELECT rowid, "expression_rows"."name" FROM "expression_rows" WHERE rowid > ? ORDER BY rowid DESC"#
    );
    let found: Vec<(i64, String)> = query.all();
    assert_eq!(
        found,
        [(9_007_199, "second".to_string()), (3, "first".to_string())]
    );
}

/// `LOG2` and `PI` are also part of SQLite's optional math functions.
#[cfg(all(
    feature = "math",
    feature = "rusqlite",
    not(any(feature = "libsql", feature = "turso"))
))]
#[drizzle::test]
fn optional_math_functions(db: &mut TestDb<ExpressionSchema>) {
    use drizzle::core::expr::{count, gt, log2, pi};

    let ExpressionSchema { rows } = schema;
    db.insert(rows)
        .values([
            InsertExpressionRow::new("alice", "2024-02-29 13:45:30").with_id(1),
            InsertExpressionRow::new("bob", "1970-01-02 00:00:00").with_id(2),
            InsertExpressionRow::new("carol", "2000-01-01 00:00:00").with_id(3),
        ])
        .execute();

    let logs: Vec<Option<f64>> = db
        .select(log2(rows.id * 4))
        .from(rows)
        .order_by(asc(rows.id))
        .all();
    assert_eq!(logs, [Some(2.0), Some(3.0), Some(f64::log2(12.0))]);

    let approximately_pi: i64 = db
        .select(count(rows.id))
        .from(rows)
        .r#where(gt(pi(), 3.1))
        .get();
    assert_eq!(approximately_pi, 3);
}
