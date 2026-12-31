use drizzle::mysql::mysql_async::Drizzle;
use drizzle::mysql::variable;

async fn check(db: Drizzle<mysql_async::Pool, ()>) {
    let _ = db
        .variable(variable::FOREIGN_KEY_CHECKS.set(false))
        .await;
}

fn main() {}
