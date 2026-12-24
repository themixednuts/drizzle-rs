use drizzle::core::expr::{Agg, Null, SQLExpr, length, max, upper};
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Item {
    #[column(primary)]
    id: i32,
    name: String,
}

fn main() {
    let item = Item::default();

    // upper(max(name)) preserves Agg — max returns Agg, upper wraps it
    let _: SQLExpr<'_, SQLiteValue, drizzle::sqlite::types::Text, Null, Agg, _> =
        upper(max(item.name));

    // length(max(name)) preserves Agg
    let _: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = length(max(item.name));
}
