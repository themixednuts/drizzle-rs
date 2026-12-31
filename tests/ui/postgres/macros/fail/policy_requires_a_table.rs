use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Users {
    #[column(PRIMARY)]
    id: i32,
}

#[PostgresIndex]
struct UsersIdIdx(Users::id);

#[PostgresPolicy(USING = "true")]
struct OnIndex(UsersIdIdx);

struct Plain;

#[PostgresPolicy(USING = "true")]
struct OnStruct(Plain);

fn main() {}
