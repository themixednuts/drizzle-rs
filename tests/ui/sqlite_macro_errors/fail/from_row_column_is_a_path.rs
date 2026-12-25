use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i32,
}

#[derive(SQLiteFromRow)]
struct Row {
    #[column(name = "id")]
    id: i32,
}

#[derive(SQLiteFromRow)]
struct Twice {
    #[column(Users::id)]
    #[column(Users::id)]
    id: i32,
}

fn main() {}
