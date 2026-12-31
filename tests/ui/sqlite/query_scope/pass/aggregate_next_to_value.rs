use drizzle::core::expr::{count, max, raw_non_null, window};
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::rusqlite::Drizzle;
use drizzle::sqlite::types::Integer;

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
    let (db, Schema { users, posts }) = Drizzle::new(conn);

    // Aggregates of the same query.
    let _: drizzle::Result<(i64, Option<i32>)> =
        db.select((count(()), max(users.age))).from(users).get();
    // Values that read no column of the query.
    let _: drizzle::Result<Vec<(i64, i32)>> = db
        .select((count(()), raw_non_null::<_, Integer>("7")))
        .from(users)
        .all();
    let _: drizzle::Result<Vec<(i64, Option<i64>)>> =
        db.select((count(()), db.count(posts))).from(users).all();
    // A window function keeps every row, so it is not an aggregate here.
    let _: drizzle::Result<Vec<(String, i64)>> = db
        .select((users.name, count(()).over(window())))
        .from(users)
        .all();
    // Computed columns are plain columns.
    let _: drizzle::Result<Option<(i32, i32)>> =
        db.select((users.id, users.age + 1)).from(users).get();
    // Prepared statements make the same checks.
    let grouped = db
        .select((users.name, count(())))
        .from(users)
        .group_by(users.name)
        .prepare()
        .into_owned();
    let _: drizzle::Result<Vec<(String, i64)>> = grouped.all(db.conn(), []);
}
