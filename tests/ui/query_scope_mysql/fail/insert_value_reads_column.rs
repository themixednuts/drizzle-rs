use drizzle::mysql::mysql_sync::Drizzle;
use drizzle::mysql::prelude::*;
use drizzle::core::expr::{row_number, upper, window};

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
    // An inserted row has no other row to read a column from or to number.
    let _ = db.insert(users).value(InsertUsers::new(1, upper(users.name))).execute();
    let _ = db.insert(users).value(InsertUsers::new(row_number().over(window()), "b")).execute();
}

fn main() {
    let _ = check;
}
