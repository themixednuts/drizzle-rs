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

#[derive(SQLiteFromRow)]
#[from(Users)]
struct Contact {
    name: String,
    email: Option<String>,
}

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (db, Schema { users, .. }) = Drizzle::new(conn);
    // `Contact` reads `email`, which is not grouped.
    let _: drizzle::Result<Vec<Contact>> = db
        .select(Contact::Select)
        .from(users)
        .group_by(users.name)
        .all();
}
