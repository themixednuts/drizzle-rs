use drizzle::core::expr::{Agg, NonNull, Null, SQLExpr, abs, count, round, sum};
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // abs(sum(price)) preserves Agg
    let _: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = abs(sum(item.price));

    // round(count(())) preserves Agg
    let _: SQLExpr<'_, SQLiteValue, _, NonNull, Agg, _> = round(count(()));

    // Negation preserves Agg: -sum(price) is still Agg
    let _: SQLExpr<'_, SQLiteValue, _, Null, Agg, _> = -sum(item.price);
}
