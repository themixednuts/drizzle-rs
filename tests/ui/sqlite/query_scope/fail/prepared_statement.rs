use drizzle::core::expr::count;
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
    let (db, Schema { users, posts }) = Drizzle::new(conn);
    // `posts` is never joined.
    let unjoined = db.select((users.name, posts.title)).from(users).prepare();
    let _: drizzle::Result<Vec<(String, String)>> = unjoined.all(db.conn(), []);
    // `name` is neither grouped nor aggregated.
    let ungrouped = db
        .select((users.name, count(())))
        .from(users)
        .group_by(users.email)
        .prepare()
        .into_owned();
    let _: drizzle::Result<Vec<(String, i64)>> = ungrouped.all(db.conn(), []);
    // `id` is an integer.
    let mistyped = db.select((users.id,)).from(users).prepare();
    let _: drizzle::Result<Option<(String,)>> = mistyped.get(db.conn(), []);
}
