use drizzle::core::expr::eq;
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

tag!(Older, "older");
tag!(Younger, "younger");

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (db, _) = Drizzle::<Schema>::new(conn);
    let (older, younger) = (Users::alias::<Older>(), Users::alias::<Younger>());
    let _: drizzle::Result<Vec<String>> = db
        .select_distinct(older.name)
        .from(older)
        .join((younger, eq(older.age, younger.age)))
        .order_by(younger.name)
        .all();
}
