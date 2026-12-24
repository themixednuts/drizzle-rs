use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Orders {
    #[column(primary)]
    id: i64,
    cents: i64,
    #[column(generated(stored, "cents * 2"))]
    doubled: i64,
}

fn main() {
    // SQLite computes the column and rejects a value for it.
    let _ = UpdateOrders::default().with_cents(1).with_doubled(2);
}
