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
            .select((users.email, posts.title))
            .from(users)
            .full_join((posts, eq(posts.author_id, users.id)))
            .rows()?
        {
            let _: (Option<String>, Option<String>) = row?;
        }
        tx.select((users.name, count(())))
            .from(users)
            .group_by(users.name)
            .rows()?;
        tx.insert(users)
            .values([InsertUsers::new(1, "a", 30)])
            .returning(())
            .rows()?;
        Ok(())
    });
}

fn main() {
    let _ = check;
}
