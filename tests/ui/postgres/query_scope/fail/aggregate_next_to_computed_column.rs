use drizzle::core::expr::count;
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

fn check(db: Drizzle<Schema>, Schema { users, .. }: Schema) {
    // Computed columns are columns too.
    let _: drizzle::Result<Vec<(i32, i64)>> =
        db.select((users.age + 1, count(users.id))).from(users).all();
}

fn main() {
    let _ = check;
}
