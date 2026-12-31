#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::{SimpleSchema, UpdateSimple};
use drizzle::core::expr::eq;
use drizzle::postgres::prelude::*;

#[test]
fn placeholders_are_numbered_and_bind_nothing() {
    let SimpleSchema { simple } = SimpleSchema::new();
    let statement = drizzle::postgres::builder::QueryBuilder::new::<SimpleSchema>()
        .update(simple)
        .set(UpdateSimple::default().with_name(simple.name.placeholder("new_name")))
        .r#where(eq(simple.name, simple.name.placeholder("old_name")))
        .to_sql();
    assert_eq!(
        statement.sql(),
        r#"UPDATE "simple" SET "name" = $1 WHERE "simple"."name" = $2"#
    );
    assert_eq!(statement.params().count(), 0);
}
