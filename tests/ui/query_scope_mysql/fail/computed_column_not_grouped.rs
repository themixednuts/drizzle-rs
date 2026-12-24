use drizzle::core::expr::{count, lower};
use drizzle::mysql::mysql_sync::Drizzle;
use drizzle::mysql::prelude::*;

#[MySQLTable]
struct Users {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    name: String,
    #[column(VARCHAR(255))]
    email: Option<String>,
}

#[MySQLTable]
struct Posts {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    title: String,
    #[column(VARCHAR(255))]
    content: Option<String>,
    author_id: u64,
}

#[derive(MySQLSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(db: Drizzle<mysql::Conn, Schema>, Schema { users, .. }: Schema) {
    // `lower(email)` reads `email`, which is not grouped.
    let _: drizzle::Result<Vec<(String, Option<String>, i64)>> = db
        .select((users.name, lower(users.email), count(())))
        .from(users)
        .group_by(users.name)
        .all();
}

fn main() {
    let _ = check;
}
