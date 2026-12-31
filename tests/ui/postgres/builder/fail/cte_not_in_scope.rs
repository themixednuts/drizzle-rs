use drizzle::core::expr::gt;
use drizzle::postgres::{builder::QueryBuilder, prelude::*};

tag!(Recent, "recent");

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
    let recent = qb
        .select((posts.user_id, posts.title))
        .from(posts)
        .into_cte(Recent);
    let (author, _) = recent.fields();
    let query = qb
        .with(&recent)
        .select(users.id)
        .from(users)
        .r#where(gt(author, 1));
    let _ = query.prepare();
}
