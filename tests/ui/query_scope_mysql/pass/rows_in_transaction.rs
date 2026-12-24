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
        tx.select(()).from(users).rows()?;
        tx.select(())
            .from(users)
            .left_join((posts, eq(posts.author_id, users.id)))
            .rows()?;
        tx.select((users.name, posts.title))
            .from(users)
            .inner_join((posts, eq(posts.author_id, users.id)))
            .rows()?;
        // Columns of the nullable side decode as `Option`.
        for row in tx
            .select((users.name, posts.title, posts.content))
            .from(users)
            .left_join((posts, eq(posts.author_id, users.id)))
            .rows()?
        {
            let _: (String, Option<String>, Option<String>) = row?;
        }
        for row in tx
            .select((users.name, posts.title))
            .from(users)
            .right_join((posts, eq(posts.author_id, users.id)))
            .rows()?
        {
            let _: (Option<String>, String) = row?;
        }
        tx.select((users.name, count(())))
            .from(users)
            .group_by(users.name)
            .rows()?;
        Ok(())
    });
}

fn main() {
    let _ = check;
}
