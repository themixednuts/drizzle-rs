use drizzle::core::expr::eq;
use drizzle::postgres::prelude::*;
use drizzle::postgres::sync::Drizzle;

tag!(TheirPosts, "their_posts");

#[PostgresTable]
struct Users {
    id: i32,
}

#[PostgresTable]
struct Posts {
    author_id: i32,
    title: String,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(db: Drizzle<Schema>, Schema { users, posts }: Schema) {
    let theirs = db
        .select((posts.author_id, posts.title))
        .from(posts)
        .r#where(eq(posts.author_id, users.id))
        .alias(TheirPosts);
    let (author_id, title) = theirs.fields();
    // A user without posts has no title.
    let _: drizzle::Result<Vec<(i32, String)>> = db
        .select((users.id, title))
        .from(users)
        .left_join_lateral((theirs, eq(author_id, users.id)))
        .all();
}

fn main() {
    let _ = check;
}
