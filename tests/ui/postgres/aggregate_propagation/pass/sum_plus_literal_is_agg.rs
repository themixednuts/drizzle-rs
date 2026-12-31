use drizzle::core::expr::{Agg, SQLExpr, sum};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // sum(price) + 5 should preserve Agg
    let expr: SQLExpr<'_, PostgresValue, _, _, Agg, _> = sum(item.price) + 5;
}
