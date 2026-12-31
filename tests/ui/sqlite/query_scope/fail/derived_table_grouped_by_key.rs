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

tag!(Everyone, "everyone");

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (db, Schema { users, .. }) = Drizzle::new(conn);
    let everyone = db
        .select(())
        .from(users)
        .union_all(db.select(()).from(users))
        .alias(Everyone);
    let columns = everyone.fields();
    // Every id is there twice.
    let _: drizzle::Result<Vec<(i32, String)>> = db
        .select((columns.id, columns.name))
        .from(everyone)
        .group_by(columns.id)
        .all();
}
