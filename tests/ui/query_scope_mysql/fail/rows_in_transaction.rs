use drizzle::core::expr::{count, eq};
use drizzle::mysql::TransactionConfig;
use drizzle::mysql::mysql_sync::Drizzle;
use drizzle::mysql::prelude::*;

#[MySQLTable]
struct Users {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    name: String,
    #[column(VARCHAR(255))]
    email: Option<String>,
}

#[MySQLTable]
struct Posts {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    title: String,
    #[column(VARCHAR(255))]
    content: Option<String>,
    author_id: u64,
}

#[derive(MySQLSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(mut db: Drizzle<mysql::Conn, Schema>, Schema { users, posts }: Schema) {
    let _ = db.transaction(TransactionConfig::default(), |tx| {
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
