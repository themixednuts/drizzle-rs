use drizzle::core::expr::{Agg, Null, SQLExpr, length, max, upper};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    name: String,
}

fn main() {
    let item = Item::default();

    // upper(max(name)) preserves Agg
    let _: SQLExpr<'_, PostgresValue, drizzle::postgres::types::Text, Null, Agg, _> =
        upper(max(item.name));

    // length(max(name)) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = length(max(item.name));
}
