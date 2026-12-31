use drizzle::core::expr::eq;
use drizzle::mysql::{builder::QueryBuilder, prelude::*};
use drizzle::mysql::mysql_sync::Drizzle;

tag!(TheirPosts, "their_posts");

#[MySQLTable]
struct Users {
    id: i32,
}

#[MySQLTable]
struct Posts {
    author_id: i32,
    title: String,
}

#[derive(MySQLSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(mut db: Drizzle<mysql::Conn, Schema>, Schema { users, posts }: Schema) {
    let qb = QueryBuilder::new::<Schema>();
    let theirs = qb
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
