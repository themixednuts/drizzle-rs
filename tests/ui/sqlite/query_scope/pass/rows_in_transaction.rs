use drizzle::core::expr::{count, eq};
use drizzle::sqlite::connection::SQLiteTransactionType;
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::rusqlite::Drizzle;

#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
    email: Option<String>,
    age: i32,
}

#[SQLiteTable]
struct Posts {
    #[column(primary)]
    id: i32,
    title: String,
    content: Option<String>,
    #[column(references = Users::id)]
    author_id: i32,
}

#[derive(SQLiteSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (mut db, Schema { users, posts }) = Drizzle::new(conn);
    let _ = db.transaction(SQLiteTransactionType::Deferred, |tx| {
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
        tx.delete(posts)
            .r#where(eq(posts.id, 1))
            .returning(posts.title)
            .rows()?;
        Ok(())
    });
}
