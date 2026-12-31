use drizzle::core::expr::{Agg, NonNull, Null, SQLExpr, abs, count, round, sum};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // abs(sum(price)) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = abs(sum(item.price));

    // round(count(())) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, NonNull, Agg, _> = round(count(()));

    // Negation: -sum(price) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, Null, Agg, _> = -sum(item.price);
}
