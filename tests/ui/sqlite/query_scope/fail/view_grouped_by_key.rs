use drizzle::sqlite::prelude::*;
use drizzle::sqlite::rusqlite::Drizzle;

#[SQLiteView(definition = "SELECT 1 AS id, 'Ada' AS name UNION ALL SELECT 1, 'Bob'")]
struct People {
    #[column(primary)]
    id: i32,
    name: String,
}

#[derive(SQLiteSchema)]
struct Schema {
    people: People,
}

fn main() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let (db, Schema { people }) = Drizzle::new(conn);
    // No constraint keeps the ids of a view apart.
    let _: drizzle::Result<Vec<(i32, String)>> = db
        .select((people.id, people.name))
        .from(people)
        .group_by(people.id)
        .all();
}
