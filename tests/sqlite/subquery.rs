#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]
//! Subqueries as only SQLite reads them; `crate::common::subquery` has the rest.
use crate::common::schema::sqlite::{InsertSimple, SimpleSchema};
use drizzle::core::expr::*;

/// SQLite uses the first row of a scalar subquery that has several.
#[drizzle::test]
fn a_scalar_subquery_may_have_several_rows(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("alpha").with_id(10),
            InsertSimple::new("beta").with_id(20),
            InsertSimple::new("gamma").with_id(30),
            InsertSimple::new("delta").with_id(40),
        ])
        .execute();

    let above_ten = db.select(simple.id).from(simple).r#where(gt(simple.id, 10));
    let average = db.select(avg(above_ten)).from(simple);
    let names: Vec<String> = db
        .select(simple.name)
        .from(simple)
        .r#where(gt(simple.id, average))
        .order_by(simple.id)
        .all();
    assert_eq!(names, ["gamma", "delta"]);
}

/// A tuple of integers is also a list of conditions on SQLite; before IN it is
/// a row value.
#[drizzle::test]
fn a_tuple_of_integers_is_a_row_value(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .value(InsertSimple::new("alice").with_id(1))
        .execute();

    let same = db.select((simple.id, simple.id)).from(simple);
    let ids: Vec<i32> = db
        .select(simple.id)
        .from(simple)
        .r#where(in_subquery((simple.id, simple.id), same))
        .all();
    assert_eq!(ids, [1]);
}
