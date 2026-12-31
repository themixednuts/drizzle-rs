use drizzle::mysql::prelude::*;

#[MySQLTable]
struct Posts {
    #[column(datetime(3), default = CURRENT_TIMESTAMP)]
    created_at: String,
    #[column(timestamp(6), on_update = "NOW()")]
    updated_at: String,
}

fn main() {}
