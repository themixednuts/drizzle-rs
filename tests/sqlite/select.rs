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

/// A tuple of more than 32 columns can be selected with and without a
/// GROUP BY.
#[cfg(feature = "col64")]
mod wide {
    use super::*;

    #[SQLiteTable]
    struct Wide {
        c0: i32,
        c1: i32,
        c2: i32,
        c3: i32,
        c4: i32,
        c5: i32,
        c6: i32,
        c7: i32,
        c8: i32,
        c9: i32,
        c10: i32,
        c11: i32,
        c12: i32,
        c13: i32,
        c14: i32,
        c15: i32,
        c16: i32,
        c17: i32,
        c18: i32,
        c19: i32,
        c20: i32,
        c21: i32,
        c22: i32,
        c23: i32,
        c24: i32,
        c25: i32,
        c26: i32,
        c27: i32,
        c28: i32,
        c29: i32,
        c30: i32,
        c31: i32,
        c32: i32,
        c33: i32,
        c34: i32,
        c35: i32,
        c36: i32,
        c37: i32,
        c38: i32,
        c39: i32,
    }

    #[derive(SQLiteSchema)]
    struct Schema {
        wide: Wide,
    }

    #[drizzle::test]
    fn forty_columns_are_read_as_one_tuple(db: &mut TestDb<Schema>) {
        let Schema { wide } = schema;
        let values = (0..40).map(|i| i.to_string()).collect::<Vec<_>>();
        result!(db.execute(SQL::raw(format!(
            "INSERT INTO wide VALUES ({})",
            values.join(",")
        ))))?;

        let query = db
            .select((
                wide.c0, wide.c1, wide.c2, wide.c3, wide.c4, wide.c5, wide.c6, wide.c7, wide.c8,
                wide.c9, wide.c10, wide.c11, wide.c12, wide.c13, wide.c14, wide.c15, wide.c16,
                wide.c17, wide.c18, wide.c19, wide.c20, wide.c21, wide.c22, wide.c23, wide.c24,
                wide.c25, wide.c26, wide.c27, wide.c28, wide.c29, wide.c30, wide.c31, wide.c32,
                wide.c33, wide.c34, wide.c35, wide.c36, wide.c37, wide.c38, wide.c39,
            ))
            .from(wide)
            .r#where(eq(wide.c39, 39))
            .group_by((
                wide.c0, wide.c1, wide.c2, wide.c3, wide.c4, wide.c5, wide.c6, wide.c7, wide.c8,
                wide.c9, wide.c10, wide.c11, wide.c12, wide.c13, wide.c14, wide.c15, wide.c16,
                wide.c17, wide.c18, wide.c19, wide.c20, wide.c21, wide.c22, wide.c23, wide.c24,
                wide.c25, wide.c26, wide.c27, wide.c28, wide.c29, wide.c30, wide.c31, wide.c32,
                wide.c33, wide.c34, wide.c35, wide.c36, wide.c37, wide.c38, wide.c39,
            ));
        let mut rows = collect_rows!(result!(query.rows())?)?;
        let row = rows.pop().expect("one row");
        assert!(rows.is_empty());
        assert_eq!((row.0, row.32, row.39), (0, 32, 39));
    }
}
