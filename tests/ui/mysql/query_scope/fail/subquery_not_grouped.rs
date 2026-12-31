use drizzle::core::expr::{count, exists, in_subquery};
use drizzle::mysql::{builder::QueryBuilder, prelude::*};
use drizzle::mysql::mysql_sync::Drizzle;

#[MySQLTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
    age: i32,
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

fn check(mut db: Drizzle<mysql::Conn, Schema>, Schema { users, posts }: Schema) {
    let qb = QueryBuilder::new::<Schema>();
    let titles = qb
        .select(posts.title)
        .from(posts)
        .group_by(posts.author_id);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(in_subquery(users.name, titles))
        .all();

    let counted = qb.select((posts.title, count(()))).from(posts);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(exists(counted))
        .all();

    // The subquery reads its own `users`.
    let names = qb.select(users.name).from(users).group_by(users.age);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(in_subquery(users.name, names))
        .all();
}

fn main() {
    let _ = check;
}
