use drizzle::core::expr::count;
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
    let _ = qb
        .select((posts.user_id, count(posts.id)))
        .from(posts)
        .group_by(posts.user_id)
        .order_by(asc(posts.title));
    let _ = users;
}
