use drizzle::core::expr::{Agg, NonNull, SQLExpr, between, sum};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // between(sum(price), 0, 100) — aggregate operand propagates Agg
    let _: SQLExpr<'_, PostgresValue, _, NonNull, Agg, _> = between(sum(item.price), 0, 100);
}
