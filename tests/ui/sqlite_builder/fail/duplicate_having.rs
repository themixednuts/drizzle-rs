use drizzle::core::expr::{count, gt};
use drizzle::sqlite::{builder::QueryBuilder, prelude::*};

#[SQLiteTable]
struct Users {
    #[column(PRIMARY)]
    id: i32,
    name: String,
}

#[SQLiteTable]
struct Posts {
    #[column(PRIMARY)]
    id: i32,
    user_id: i32,
    title: String,
}

#[derive(SQLiteSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn main() {
    let qb = QueryBuilder::new::<Schema>();
    let Schema { users, posts } = Schema::new();
    let _ = posts;
    let _ = qb
        .select(users.id)
        .from(users)
        .group_by(users.id)
        .having(gt(count(users.id), 0))
        .having(gt(count(users.id), 1));
}
