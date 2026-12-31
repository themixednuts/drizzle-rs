use drizzle::core::expr::eq;
use drizzle::postgres::{builder::QueryBuilder, prelude::*};

#[PostgresTable]
struct Users {
    id: i32,
}

#[PostgresTable]
struct Posts {
    author_id: i32,
    title: String,
}

#[PostgresTable]
struct Targets {
    title: String,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
    targets: Targets,
}

fn main() {
    let builder = QueryBuilder::new::<Schema>();
    let Schema { users, posts, targets } = Schema::new();
    // A user without posts has no title.
    let titles = || {
        builder
            .select(posts.title)
            .from(users)
            .left_join((posts, eq(posts.author_id, users.id)))
    };
    let _ = builder.insert(targets).select(titles());
    let _ = builder.insert(targets).columns(targets.title).select(titles());
}
