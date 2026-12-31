use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Users {
    #[column(primary)]
    id: i32,
    email: String,
}

#[PostgresTable]
struct Accounts {
    #[column(primary)]
    id: i32,
    email: String,
}

#[PostgresIndex]
struct EmailsIdx(Users::email, Accounts::email);

fn main() {}
