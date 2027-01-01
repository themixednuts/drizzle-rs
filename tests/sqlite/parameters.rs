#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

//! SQLite placeholder rendering (`:name`). Binding and execution contracts live
//! in `crate::common::prepared`.

use crate::common::schema::sqlite::{InsertSimple, SimpleSchema, UpdateSimple};
use drizzle::core::expr::*;
use drizzle::sql;
use drizzle::sqlite::prelude::*;
use drizzle_core::prepared::{PreparedStatement, prepare_render, prepare_render_with};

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

#[drizzle::test]
fn a_name_that_is_no_identifier_is_written_as_a_position(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([InsertSimple::new("Ada"), InsertSimple::new("Grace")])
        .execute();

    let (name, id) = (
        simple.name.placeholder("user-name"),
        simple.id.placeholder("id"),
    );
    let query = db.select(simple.id).from(simple).r#where(or(
        eq(simple.name, name),
        or(eq(simple.id, id), eq(simple.name, name)),
    ));
    assert!(
        query
            .to_sql()
            .sql()
            .ends_with(r#"("simple"."name" = ? OR ("simple"."id" = :id OR "simple"."name" = ?1))"#)
    );

    let find = query.prepare();
    let found: Vec<i32> = find.all(drizzle_client!(), [id.bind(0), name.bind("Grace")]);
    assert_eq!(found, [2]);
}

#[test]
fn both_styles_read_the_same_values() {
    use drizzle::core::{Placeholder, SQLParam, dialect::ParamStyle};

    fn texts<V: SQLParam>(query: &SQL<'_, V>) -> (String, String) {
        let (named, by_name) = query.build_with(ParamStyle::Named);
        let (positions, by_position) = query.build_with(ParamStyle::Question);
        assert!(std::ptr::eq(by_name[0], by_position[0]));
        assert_eq!(by_name.len(), by_position.len());
        (named, positions)
    }

    let (a, b) = (Placeholder::named("a"), Placeholder::named("b"));
    let query: SQL<'_, SQLiteValue<'_>> = sql!("SELECT {1}, {a}, {b}, {a}, {2}, {b}");
    assert_eq!(
        texts(&query),
        (
            "SELECT ?, :a, :b, :a, ?, :b".into(),
            "SELECT ?, ?, ?, ?2, ?, ?3".into(),
        )
    );

    // A statement prepared in one style takes the style of the query around it.
    let inner = prepare_render_with(&query, ParamStyle::Question);
    assert_eq!(inner.sql(), "SELECT ?, ?, ?, ?2, ?, ?3");
    let outer: SQL<'_, SQLiteValue<'_>> = sql!("SELECT {3}, {b}, ({inner})");
    assert_eq!(
        texts(&outer),
        (
            "SELECT ?, :b, (SELECT ?, :a, :b, :a, ?, :b)".into(),
            "SELECT ?, ?, (SELECT ?, ?, ?2, ?4, ?, ?2)".into(),
        )
    );
}

/// `SELECT … WHERE name = :name`, as a query shows it.
#[cfg(any(feature = "rusqlite", feature = "turso"))]
fn select_by_name(simple: crate::common::schema::sqlite::Simple) -> String {
    use drizzle::core::{SQLColumn, expr::eq};
    drizzle::sqlite::builder::QueryBuilder::new::<SimpleSchema>()
        .select(simple.id)
        .from(simple)
        .r#where(eq(simple.name, simple.name.placeholder("name")))
        .to_sql()
        .sql()
}

#[cfg(feature = "rusqlite")]
#[test]
fn rusqlite_binds_the_text_of_a_query_by_name() {
    let (db, SimpleSchema { simple }) =
        crate::common::helpers::rusqlite_setup::setup_db::<SimpleSchema>();
    db.insert(simple)
        .values([InsertSimple::new("Ada"), InsertSimple::new("Grace")])
        .execute()
        .expect("insert");
    let id: i32 = db
        .conn()
        .query_row(
            &select_by_name(simple),
            rusqlite::named_params! { ":name": "Grace" },
            |row| row.get(0),
        )
        .expect("a row");
    assert_eq!(id, 2);
}

#[cfg(feature = "turso")]
#[tokio::test]
async fn turso_binds_the_text_of_a_query_by_name() {
    let (db, SimpleSchema { simple }) =
        crate::common::helpers::turso_setup::setup_db::<SimpleSchema>().await;
    db.insert(simple)
        .values([InsertSimple::new("Ada"), InsertSimple::new("Grace")])
        .execute()
        .await
        .expect("insert");
    let mut rows = db
        .conn()
        .query(&select_by_name(simple), ((":name", "Grace"),))
        .await
        .expect("query");
    let row = rows.next().await.expect("step").expect("a row");
    assert_eq!(row.get::<i64>(0).expect("id"), 2);
}
