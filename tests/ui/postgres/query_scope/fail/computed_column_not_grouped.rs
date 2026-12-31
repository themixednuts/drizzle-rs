use drizzle::core::expr::{count, lower};
use drizzle::postgres::prelude::*;
use drizzle::postgres::sync::Drizzle;

#[PostgresTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
    email: Option<String>,
    age: i32,
}

#[PostgresTable]
struct Posts {
    #[column(primary)]
    id: i32,
    title: String,
    content: Option<String>,
    #[column(references = Users::id)]
    author_id: i32,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(db: Drizzle<Schema>, Schema { users, .. }: Schema) {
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
