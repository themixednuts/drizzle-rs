use drizzle::mysql::prelude::*;

#[MySQLTable]
struct InvalidSQLiteColumnOption {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i32,
}

fn main() {}
