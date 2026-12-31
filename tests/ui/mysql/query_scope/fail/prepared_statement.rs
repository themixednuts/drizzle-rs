use drizzle::core::expr::count;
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

fn check(mut db: Drizzle<mysql::Conn, Schema>, Schema { users, posts }: Schema) {
    // `posts` is never joined.
    let unjoined = db.select((users.name, posts.title)).from(users).prepare();
    let _: drizzle::Result<Vec<(String, String)>> = unjoined.all(db.conn_mut(), []);
    // `name` is neither grouped nor aggregated.
    let ungrouped = db
        .select((users.name, count(())))
        .from(users)
        .group_by(users.email)
        .prepare()
        .into_owned();
    let _: drizzle::Result<Vec<(String, i64)>> = ungrouped.all(db.conn_mut(), []);
    // `id` is an integer.
    let mistyped = db.select((users.id,)).from(users).prepare();
    let _: drizzle::Result<Option<(String,)>> = mistyped.get(db.conn_mut(), []);
}

fn main() {
    let _ = check;
}
