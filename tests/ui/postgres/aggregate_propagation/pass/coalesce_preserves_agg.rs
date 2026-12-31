use drizzle::core::expr::{Agg, SQLExpr, coalesce, sum};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // coalesce(sum(price), 0) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = coalesce(sum(item.price), 0);
}
