#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use crate::common::schema::sqlite::{InsertSimple, SimpleSchema};
use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;

/// The handle is only borrowed, so a query of its own can sit inside another.
#[drizzle::test]
fn queries_of_one_handle_nest(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(1),
            InsertSimple::new("b").with_id(2),
            InsertSimple::new("c").with_id(3),
        ])
        .execute();
    let last = || {
        db.select(simple.id)
            .from(simple)
            .order_by(desc(simple.id))
            .limit(1)
    };
    let ids = || db.select(simple.id).from(simple);

    let union: Vec<i32> = ids()
        .r#where(eq(simple.id, 1))
        .union(last())
        .order_by(simple.id)
        .all();
    assert_eq!(union, [1, 3]);
    let union_all: Vec<i32> = ids().union_all(last()).order_by(simple.id).all();
    assert_eq!(union_all, [1, 2, 3, 3]);
    let intersect: Vec<i32> = ids().intersect(last()).all();
    assert_eq!(intersect, [3]);
    let except: Vec<i32> = ids().except(last()).order_by(simple.id).all();
    assert_eq!(except, [1, 2]);

    let below: Vec<(i32, Option<i64>)> = db
        .select((simple.id, db.count(simple)))
        .from(simple)
        .r#where(lt(simple.id, db.count(simple)))
        .order_by(simple.id)
        .all();
    assert_eq!(below, [(1, Some(3)), (2, Some(3))]);
}

// NUMERIC affinity stores a whole-number REAL as INTEGER, so these cells come
// back from SQLite with a different storage class than the field's type.
#[SQLiteTable(NAME = "numeric_affinity")]
struct NumericAffinity {
    #[column(primary)]
    id: i32,
    #[column(numeric)]
    price: f64,
    #[column(numeric)]
    discount: Option<f64>,
}

#[derive(SQLiteSchema)]
struct NumericAffinitySchema {
    numeric_affinity: NumericAffinity,
}

#[drizzle::test]
fn numeric_affinity_reals_stored_as_integers_decode(db: &mut TestDb<NumericAffinitySchema>) {
    let NumericAffinitySchema { numeric_affinity } = schema;

    db.insert(numeric_affinity)
        .values([InsertNumericAffinity::new(10.0).with_discount(4.0)])
        .execute();

    let rows: Vec<SelectNumericAffinity> = db.select(()).from(numeric_affinity).all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].price, 10.0);
    assert_eq!(rows[0].discount, Some(4.0));
}

#[SQLiteTable(NAME = "loose_integers")]
struct LooseInteger {
    #[column(primary)]
    id: i32,
    n: i64,
    small: i32,
    flag: bool,
}

#[derive(SQLiteSchema)]
struct LooseIntegerSchema {
    loose_integers: LooseInteger,
}

/// A column without INTEGER affinity keeps integers written as TEXT or REAL
/// in that storage class. A selected column decodes them as a table model
/// does: integer TEXT, an integral REAL in range, and `'1'`/`'yes'` or
/// `1.0` for a bool.
#[drizzle::test]
fn integers_stored_as_text_or_real_decode_in_selected_columns(db: &mut TestDb<LooseIntegerSchema>) {
    let LooseIntegerSchema { loose_integers } = schema;
    result!(db.execute(SQL::raw(r#"DROP TABLE "loose_integers""#)))?;
    result!(db.execute(SQL::raw(
        r#"CREATE TABLE "loose_integers" ("id" INTEGER PRIMARY KEY, "n", "small", "flag")"#
    )))?;
    result!(db.execute(SQL::raw(
        r#"INSERT INTO "loose_integers" VALUES
           (1, '42', '-7', '1'),
           (2, 42.0, -7.0, 1.0),
           (3, '9007199254740993', '0', 'no')"#
    )))?;

    let expected = [
        (42, -7, true),
        (42, -7, true),
        (9_007_199_254_740_993, 0, false),
    ];
    let selected: Vec<(i64, i32, bool)> = db
        .select((loose_integers.n, loose_integers.small, loose_integers.flag))
        .from(loose_integers)
        .order_by([asc(loose_integers.id)])
        .all();
    assert_eq!(selected, expected);

    let models: Vec<SelectLooseInteger> = db
        .select(())
        .from(loose_integers)
        .order_by([asc(loose_integers.id)])
        .all();
    let from_models: Vec<_> = models
        .iter()
        .map(|row| (row.n, row.small, row.flag))
        .collect();
    assert_eq!(from_models, expected);

    // Values that are not integers fail in both, rather than truncating.
    result!(db.execute(SQL::raw(
        r#"UPDATE "loose_integers" SET "n" = 1.5, "small" = '3000000000', "flag" = 'maybe'"#
    )))?;
    let n: Result<Vec<(i64,)>, _> =
        result!(db.select((loose_integers.n,)).from(loose_integers).all());
    assert!(n.is_err(), "a fractional REAL is not an i64");
    let small: Result<Vec<(i32,)>, _> = result!(
        db.select((loose_integers.small,))
            .from(loose_integers)
            .all()
    );
    assert!(small.is_err(), "TEXT out of range for i32");
    let flag: Result<Vec<(bool,)>, _> =
        result!(db.select((loose_integers.flag,)).from(loose_integers).all());
    assert!(flag.is_err(), "TEXT that is not a bool");
    let models: Result<Vec<SelectLooseInteger>, _> =
        result!(db.select(()).from(loose_integers).all());
    assert!(models.is_err());
}
