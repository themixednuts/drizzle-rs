use drizzle::mysql::prelude::*;

#[derive(MySQLEnum, Clone, Copy, Debug, Default, PartialEq)]
enum Status {
    #[default]
    Draft,
    Published,
}

#[MySQLTable]
struct Posts {
    #[column(primary)]
    id: u64,
    #[column(enum, default = "Archived")]
    status: Status,
}

fn main() {}
