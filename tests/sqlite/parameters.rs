#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

//! SQLite placeholder rendering (`:name`). Binding and execution contracts live
//! in `crate::common::prepared`.

#[cfg(all(feature = "serde", feature = "uuid"))]
use crate::common::schema::sqlite::InsertSimple;
use crate::common::schema::sqlite::{SimpleSchema, UpdateSimple};
use drizzle::core::expr::*;
use drizzle::sql;
use drizzle::sqlite::prelude::*;
use drizzle_core::prepared::{PreparedStatement, prepare_render};

#[cfg(all(feature = "serde", feature = "uuid"))]
#[drizzle::test]
fn test_insert_with_placeholders(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    // Create a typed placeholder from the column
    let user_name = simple.name.placeholder("user_name");

    // Create insert model with typed placeholder
    let insert_data = InsertSimple::new(user_name);

    // Insert the data (should preserve the placeholder in the SQL)
    let insert_result = db.insert(simple).values([insert_data]);

    // Check that the generated SQL contains the placeholder
    let sql_string = insert_result.to_sql().sql();

    // The SQL should contain the named placeholder
    assert!(
        sql_string.contains(":user_name"),
        "SQL should contain the :user_name placeholder"
    );

    // Test that parameters are correctly preserved
    let sql = insert_result.to_sql();
    let params: Vec<_> = sql.params().collect();
    assert!(
        params.is_empty(),
        "Should have no bound parameters since we used a placeholder"
    );
}

#[drizzle::test]
fn test_update_with_placeholders_sql(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    // Create typed placeholders from columns
    let new_name = simple.name.placeholder("new_name");
    let old_name = simple.name.placeholder("old_name");

    // Create update with placeholder in SET and WHERE
    let update = UpdateSimple::default().with_name(new_name);
    let stmt = db
        .update(simple)
        .set(update)
        .r#where(eq(simple.name, old_name));

    let sql = stmt.to_sql();
    let sql_string = sql.sql();

    // Verify SQL structure
    assert!(
        sql_string.starts_with("UPDATE"),
        "Should be an UPDATE statement, got: {}",
        sql_string
    );
    assert!(
        sql_string.contains("\"simple\""),
        "Should reference the simple table, got: {}",
        sql_string
    );
    assert!(
        sql_string.contains(":new_name"),
        "SET clause should contain :new_name placeholder, got: {}",
        sql_string
    );
    assert!(
        sql_string.contains(":old_name"),
        "WHERE clause should contain :old_name placeholder, got: {}",
        sql_string
    );

    // All values are placeholders, so there should be no bound parameters
    let params: Vec<_> = sql.params().collect();
    assert!(
        params.is_empty(),
        "Should have no bound parameters since all values are placeholders, got {} params",
        params.len()
    );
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

    assert_eq!(text, "SELECT ? , :age , ?");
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
