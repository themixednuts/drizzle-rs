use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Users {
    user_id: i32,
    #[allow(non_snake_case)]
    userId: i32,
    new: bool,
}

#[SQLiteTable]
struct Empty {}

fn main() {}
