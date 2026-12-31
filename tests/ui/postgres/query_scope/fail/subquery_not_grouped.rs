use drizzle::core::expr::{count, exists, in_subquery};
use drizzle::postgres::prelude::*;
use drizzle::postgres::sync::Drizzle;

#[PostgresTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
    age: i32,
}

#[PostgresTable]
struct Posts {
    #[column(primary)]
    id: i32,
    author_id: i32,
    title: String,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

fn check(db: Drizzle<Schema>, Schema { users, posts }: Schema) {
    let titles = db
        .select(posts.title)
        .from(posts)
        .group_by(posts.author_id);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(in_subquery(users.name, titles))
        .all();

    let counted = db.select((posts.title, count(()))).from(posts);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(exists(counted))
        .all();

    // The subquery reads its own `users`.
    let names = db.select(users.name).from(users).group_by(users.age);
    let _: drizzle::Result<Vec<(i32,)>> = db
        .select((users.id,))
        .from(users)
        .r#where(in_subquery(users.name, names))
        .all();
}

fn main() {
    let _ = check;
}
