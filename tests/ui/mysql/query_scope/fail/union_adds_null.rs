use drizzle::core::expr::eq;
use drizzle::mysql::{builder::QueryBuilder, prelude::*};
use drizzle::mysql::mysql_sync::Drizzle;

#[MySQLTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
}

#[MySQLTable]
struct Posts {
    #[column(primary)]
    id: i32,
    author_id: i32,
    title: String,
}

#[derive(MySQLSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

tag!(Names, "names");

fn check(mut db: Drizzle<mysql::Conn, Schema>, Schema { users, posts }: Schema) {
    let qb = QueryBuilder::new::<Schema>();
    // A user without posts has no title.
    macro_rules! titles {
        () => {
            qb.select((posts.title,))
                .from(users)
                .left_join((posts, eq(posts.author_id, users.id)))
        };
    }
    let _: drizzle::Result<Vec<(String,)>> =
        db.select((users.name,)).from(users).union(titles!()).all();

    let names = qb.select((users.name,)).from(users).alias(Names);
    let _: drizzle::Result<Vec<(String,)>> = db.select(()).from(names).union(titles!()).all();
}

fn main() {
    let _ = check;
}
