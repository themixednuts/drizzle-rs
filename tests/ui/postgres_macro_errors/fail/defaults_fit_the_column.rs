use drizzle::postgres::prelude::*;

#[PostgresTable]
struct Settings {
    #[column(default = 1)]
    enabled: bool,
    #[column(default = 40000)]
    size: i16,
    #[column(varchar(3), default = "four")]
    code: String,
}

fn main() {}
