use drizzle::sqlite::pragma::{self, Synchronous};

fn main() {
    let _ = pragma::JOURNAL_MODE.set(Synchronous::Full);
    let _ = pragma::BUSY_TIMEOUT.set(5000);
    let _ = pragma::table_info(1);
}
