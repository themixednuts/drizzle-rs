use drizzle::postgres::prelude::*;
use drizzle::core::expr::{row_number, upper, window};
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
    // An inserted row has no other row to read a column from or to number.
    let _ = db.insert(users).values([InsertUsers::new(1, upper(users.name), 30)]).execute();
    let _ = db.insert(users).values([InsertUsers::new(row_number().over(window()), "b", 30)]).execute();
}

fn main() {
    let _ = check;
}
