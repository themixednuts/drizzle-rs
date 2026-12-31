use drizzle::core::expr::{Agg, SQLExpr, count, gt};
use drizzle::sqlite::prelude::*;

fn main() {
    // gt(count(()), 5) should preserve Agg
    let _: SQLExpr<'_, SQLiteValue, _, _, Agg, _> = gt::<SQLiteValue, _, _>(count(()), 5i64);
}
