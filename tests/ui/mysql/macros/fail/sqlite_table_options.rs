use drizzle::mysql::prelude::*;

#[MySQLTable(STRICT)]
struct InvalidSQLiteTableOption {
    id: i32,
}

fn main() {}
