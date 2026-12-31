use drizzle::core::expr::count;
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
    let ungrouped = qb.select((posts.user_id, count(posts.id))).from(posts);
    let compound = qb
        .select((users.id, count(users.name)))
        .from(users)
        .group_by(users.id)
        .union(ungrouped);
    let _ = compound.prepare();
}
