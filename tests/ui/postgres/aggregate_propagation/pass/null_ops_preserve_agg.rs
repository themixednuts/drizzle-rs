use drizzle::core::expr::{Agg, NonNull, SQLExpr, count, is_not_null, is_null, nullif, sum};
use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Item {
    #[column(primary)]
    id: i32,
    price: i32,
}

fn main() {
    let item = Item::default();

    // is_null(sum(price)) preserves Agg
    let _: SQLExpr<'_, PostgresValue, drizzle::postgres::types::Boolean, NonNull, Agg, _> =
        is_null(sum(item.price));

    // is_not_null(count(())) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = is_not_null(count::<PostgresValue, _>(()));

    // nullif(sum(price), sum(price)) preserves Agg
    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = nullif(sum(item.price), sum(item.price));
}
