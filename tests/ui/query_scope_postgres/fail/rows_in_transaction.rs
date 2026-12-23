use drizzle::core::expr::{count, eq};
use drizzle::postgres::common::PostgresTransactionType;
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
    let _ = db.transaction(PostgresTransactionType::default(), |tx| {
        // `posts` is never joined, so `posts.title` is not a column of the result.
        tx.select((users.name, posts.title)).from(users).rows()?;
        // `name` is neither grouped nor aggregated.
        tx.select((users.name, count(())))
            .from(users)
            .group_by(users.email)
            .rows()?;
        // `title` is NULL for a user without posts, but `rows` reads a `String`.
        tx.select((users.name, posts.title))
            .from(users)
            .left_join((posts, eq(posts.author_id, users.id)))
            .rows()?;
        Ok(())
    });
}

fn main() {
    let _ = check;
}
