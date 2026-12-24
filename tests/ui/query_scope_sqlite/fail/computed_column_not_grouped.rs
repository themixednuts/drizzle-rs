use drizzle::core::expr::{count, lower};
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::rusqlite::Drizzle;

#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
    email: Option<String>,
    age: i32,
}

#[SQLiteTable]
struct Posts {
    #[column(primary)]
    id: i32,
    title: String,
    content: Option<String>,
    #[column(references = Users::id)]
    author_id: i32,
}

#[derive(SQLiteSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (db, Schema { users, .. }) = Drizzle::new(conn);
    // `lower(email)` reads `email`, which is not grouped.
    let _: drizzle::Result<Vec<(String, Option<String>, i64)>> = db
        .select((users.name, lower(users.email), count(())))
        .from(users)
        .group_by(users.name)
        .all();
}
