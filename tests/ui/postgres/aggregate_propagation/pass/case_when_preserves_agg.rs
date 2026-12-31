use drizzle::core::expr::{Agg, SQLExpr, case, count, gt};
use drizzle::postgres::prelude::*;

fn main() {
    // CASE WHEN with aggregate condition and literal result preserves Agg
    let expr = case::<PostgresValue>()
        .when(gt(count(()), 5i64), 1)
        .r#else(0);

    let _: SQLExpr<'_, PostgresValue, _, _, Agg, _> = expr;
}
