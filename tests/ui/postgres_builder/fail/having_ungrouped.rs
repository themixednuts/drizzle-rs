use drizzle::core::expr::{count, eq, gt};
use drizzle::postgres::{builder::QueryBuilder, prelude::*};

#[PostgresTable]
struct Users {
    #[column(PRIMARY)]
    id: i32,
    name: String,
}

#[PostgresTable]
struct Posts {
    #[column(PRIMARY)]
    id: i32,
    user_id: i32,
    title: String,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn main() {
    let qb = QueryBuilder::new::<Schema>();
    let Schema { users, posts } = Schema::new();
    let _ = qb
        .select(posts.user_id)
        .from(posts)
        .group_by(posts.user_id)
        .having((gt(count(posts.id), 1), eq(posts.title, "a")));
    let _ = users;
}
