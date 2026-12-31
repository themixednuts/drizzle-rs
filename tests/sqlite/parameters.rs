#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

//! SQLite placeholder rendering (`:name`). Binding and execution contracts live
//! in `crate::common::prepared`.

use crate::common::schema::sqlite::{InsertSimple, SimpleSchema, UpdateSimple};
use drizzle::core::expr::*;
use drizzle::sql;
use drizzle::sqlite::prelude::*;
use drizzle_core::prepared::{PreparedStatement, prepare_render};

#[drizzle::test]
fn models_take_placeholders(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let (old, new) = (
        simple.name.placeholder("old"),
        simple.name.placeholder("new"),
    );

    let insert = db.insert(simple).values([InsertSimple::new(new)]).to_sql();
    assert_eq!(
        insert.sql(),
        r#"INSERT INTO "simple" ("name") VALUES (:new)"#
    );
    assert_eq!(insert.params().count(), 0);

    let update = db
        .update(simple)
        .set(UpdateSimple::default().with_name(new))
        .r#where(eq(simple.name, old))
        .to_sql();
    assert_eq!(
        update.sql(),
        r#"UPDATE "simple" SET "name" = :new WHERE "simple"."name" = :old"#
    );
    assert_eq!(update.params().count(), 0);
}

/// Values a query was built from, which end before the query does.
fn stored(name: &str) -> SQL<'static, SQLiteValue<'static>> {
    let query: SQL<'_, SQLiteValue<'_>> = sql!("SELECT {name} WHERE 1 = {1}");
    query.into_owned()
}

#[test]
fn an_owned_fragment_joins_a_query_that_borrows() {
    let fragment = stored(&String::from("Ada"));
    let borrowed = String::from("Grace");

    // `into_owned` gives the lifetime the rest of the query has.
    let query: SQL<'_, SQLiteValue<'_>> = fragment
        .into_owned()
        .append(sql!(" UNION SELECT {borrowed.as_str()}"));

    let (text, params) = query.build();
    assert_eq!(text, "SELECT ? WHERE 1 = ? UNION SELECT ?");
    assert_eq!(
        params.as_slice(),
        [
            &SQLiteValue::from("Ada"),
            &SQLiteValue::Integer(1),
            &SQLiteValue::from("Grace"),
        ]
    );
}

#[test]
fn a_stored_prepared_statement_lends_its_values() {
    fn stored(name: &str) -> PreparedStatement<'static, SQLiteValue<'static>> {
        let age = Placeholder::named("age");
        let query: SQL<'_, SQLiteValue<'_>> = sql!("SELECT {name}, {age}, {2}");
        prepare_render(&query).into_owned()
    }

    let prepared = stored(&String::from("Ada"));
    let age = String::from("36");
    let (text, values) = prepared
        .bind([ParamBind::new("age", SQLiteValue::from(age.as_str()))])
        .expect("the binding matches");

    assert_eq!(text, "SELECT ?, :age, ?");
    assert_eq!(
        values.as_slice(),
        [
            SQLiteValue::from("Ada"),
            SQLiteValue::from("36"),
            SQLiteValue::Integer(2),
        ]
    );
    assert!(
        matches!(&values[0], SQLiteValue::Text(std::borrow::Cow::Borrowed(_))),
        "a stored value is lent, not copied"
    );
}

#[test]
fn a_statement_without_parameters_renders_once() {
    let query: SQL<'_, SQLiteValue<'_>> = sql!("SELECT 1");
    let prepared = prepare_render(&query);

    assert_eq!(prepared.external_param_count(), 0);
    let (text, values) = prepared.bind([]).expect("nothing to bind");
    assert_eq!(text, "SELECT 1");
    assert!(values.is_empty());
    assert_eq!(prepared.to_sql().sql(), "SELECT 1");
}
