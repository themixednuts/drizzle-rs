use drizzle::core::expr::count;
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

fn check(mut db: Drizzle<Schema>, Schema { users, posts }: Schema) {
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
