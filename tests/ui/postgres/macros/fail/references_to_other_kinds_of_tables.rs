use drizzle::postgres::prelude::*;

#[PostgresTable(unlogged)]
struct Cache {
    #[column(primary)]
    id: i32,
}

#[PostgresTable]
struct Users {
    #[column(references = Cache::id)]
    cache_id: i32,
}

#[PostgresTable(temporary)]
struct Session {
    #[column(references = Users::cache_id)]
    cache_id: i32,
}

fn main() {}
