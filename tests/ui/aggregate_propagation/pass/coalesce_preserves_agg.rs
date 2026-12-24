use drizzle::core::expr::{Agg, SQLExpr, coalesce, sum};
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();
    // coalesce(sum(col), 0) should preserve Agg
    let _: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = coalesce(sum(item.price), 0);
}
