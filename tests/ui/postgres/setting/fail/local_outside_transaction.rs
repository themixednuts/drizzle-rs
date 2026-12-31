use drizzle::postgres::setting;
use drizzle::postgres::sync::Drizzle;
use std::time::Duration;

fn check(db: &Drizzle<()>) {
    let _ = db.setting(setting::LOCK_TIMEOUT.get());
    let _ = db.setting(setting::LOCK_TIMEOUT.set(Duration::ZERO));
    let _ = db.setting(setting::LOCK_TIMEOUT.set_local(Duration::ZERO));
}

fn main() {}
