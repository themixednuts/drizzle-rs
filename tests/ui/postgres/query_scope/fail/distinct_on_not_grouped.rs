use drizzle::core::expr::max;
use drizzle::postgres::prelude::*;
use drizzle::postgres::sync::Drizzle;

#[PostgresTable]
struct Posts {
    #[column(primary)]
    id: i32,
    author_id: i32,
    title: String,
}

#[derive(PostgresSchema)]
struct Schema {
    posts: Posts,
}

fn check(db: Drizzle<Schema>, Schema { posts }: Schema) {
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select_distinct_on(posts.title, (posts.author_id,))
        .from(posts)
        .group_by(posts.author_id)
        .all();

    let _: drizzle::Result<Vec<(i32,)>> = db
        .select_distinct_on(max(posts.title), (posts.id,))
        .from(posts)
        .all();
}

fn main() {
    let _ = check;
}
