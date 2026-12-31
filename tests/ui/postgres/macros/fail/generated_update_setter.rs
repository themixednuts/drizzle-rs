use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Orders {
    #[column(primary, identity(always))]
    id: i32,
    cents: i32,
    #[column(generated(stored, "cents * 2"))]
    doubled: i32,
}

fn main() {
    // PostgreSQL writes both columns itself and rejects a value for them.
    let _ = UpdateOrders::default().with_cents(1).with_id(2);
    let _ = UpdateOrders::default().with_cents(1).with_doubled(2);
}
