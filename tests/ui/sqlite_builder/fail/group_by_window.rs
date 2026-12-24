use drizzle::core::expr::{row_number, window};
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
        .group_by(row_number().over(window().order_by(users.id)));
}
