use drizzle::core::expr::{Agg, NonNull, SQLExpr, count, in_array};
use drizzle::sqlite::prelude::*;

fn main() {
    // in_array(count(()), [1, 2, 3]) — aggregate tested against scalar array
    let _: SQLExpr<'_, SQLiteValue, drizzle::sqlite::types::Integer, NonNull, Agg, _> =
        in_array(count(()), [1i64, 2, 3]);
}
