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

#[derive(PostgresFromRow)]
#[from(Users)]
struct Contact {
    name: String,
    email: Option<String>,
}

fn check(db: Drizzle<Schema>, Schema { users, .. }: Schema) {
    // `Contact` reads `email`, which is not grouped.
    let _: drizzle::Result<Vec<Contact>> = db
        .select(Contact::Select)
        .from(users)
        .group_by(users.name)
        .all();
}

fn main() {
    let _ = check;
}
