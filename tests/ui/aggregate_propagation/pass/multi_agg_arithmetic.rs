use drizzle::core::expr::{Agg, SQLExpr, count, sum};
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // sum(price) + count(()) — two aggregates combined remain Agg
    let combined: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = sum(item.price) + count(());
}
