use drizzle::sqlite::prelude::*;
use drizzle::core::expr::{row_number, upper, window};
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
    // An inserted row has no other row to read a column from or to number.
    let _ = db.insert(users).values([InsertUsers::new(1, upper(users.name), 30)]).execute();
    let _ = db.insert(users).values([InsertUsers::new(row_number().over(window()), "b", 30)]).execute();
}
