use drizzle::postgres::prelude::*;
use drizzle::postgres::sync::Drizzle;

#[PostgresTable]
struct Users {
    id: i32,
}

#[PostgresTable]
struct Posts {
    author_id: i32,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(db: Drizzle<Schema>, Schema { users, posts }: Schema) {
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select_distinct_on(posts.author_id, (users.id,))
        .from(users)
        .all();
}

fn main() {
    let _ = check;
}
