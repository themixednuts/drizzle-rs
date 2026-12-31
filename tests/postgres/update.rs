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

#[PostgresTable(name = "stock")]
struct Stock {
    #[column(primary)]
    id: i32,
    amount: i32,
}

#[PostgresTable(name = "delivery")]
struct Delivery {
    #[column(primary)]
    id: i32,
    amount: i32,
}

#[derive(PostgresSchema)]
struct StockSchema {
    stock: Stock,
    delivery: Delivery,
}

/// With a FROM source, `*` and a bare column name would be of both tables.
#[drizzle::test]
fn returning_every_column_is_of_one_table(db: &mut TestDb<StockSchema>) {
    let StockSchema { stock, delivery } = schema;
    db.insert(stock).value(InsertStock::new(1, 0)).execute();
    db.insert(delivery)
        .value(InsertDelivery::new(7, 5))
        .execute();

    let updated: Vec<SelectStock> = db
        .update(stock)
        .set(UpdateStock::default().with_amount(5))
        .from(delivery)
        .r#where(eq(stock.id, 1))
        .returning(())
        .all();
    assert_eq!((updated[0].id, updated[0].amount), (1, 5));
    let source: Vec<SelectDelivery> = db
        .update(stock)
        .set(UpdateStock::default().with_amount(6))
        .from(delivery)
        .r#where(eq(stock.id, 1))
        .returning(delivery)
        .all();
    assert_eq!((source[0].id, source[0].amount), (7, 5));
}
