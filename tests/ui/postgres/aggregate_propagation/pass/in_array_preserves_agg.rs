use drizzle::core::expr::{Agg, NonNull, SQLExpr, count, in_array};
use drizzle::postgres::prelude::*;

fn main() {
    // in_array(count(()), [1, 2, 3]) — aggregate tested against scalar array
    let _: SQLExpr<'_, PostgresValue, _, NonNull, Agg, _> = in_array(count(()), [1i64, 2, 3]);
}
