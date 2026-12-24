use drizzle::core::expr::{Agg, SQLExpr, sum};
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();
    // sum(price) + 5 should preserve Agg
    let _: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = sum(item.price) + 5;
}
