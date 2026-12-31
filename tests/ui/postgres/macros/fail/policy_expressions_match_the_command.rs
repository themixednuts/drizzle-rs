use drizzle::postgres::prelude::*;

#[PostgresTable(rls)]
struct Users {
    #[column(primary)]
    id: i32,
}

#[PostgresPolicy(for = "SELECT", using = "true", with_check = "true")]
struct Reads(Users);

#[PostgresPolicy(for = "INSERT", using = "true")]
struct Inserts(Users);

fn main() {}
