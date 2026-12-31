use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

use super::report::{SharedTrail, Trail, TrailGuard};

/// A driver's `Drizzle` on a database of the test's own.
///
/// `C` is what belongs to that database, such as its file. It is dropped after
/// the connection is closed.
pub struct TestDb<D, C> {
    pub db: D,
    pub database: C,
    trail: SharedTrail,
}

impl<D, C> TestDb<D, C> {
    pub fn new(db: D, database: C, driver: &'static str, ddl: Vec<String>) -> Self {
        let trail = Trail {
            driver,
            ddl,
            ..Trail::default()
        };
        Self {
            db,
            database,
            trail: Arc::new(Mutex::new(trail)),
        }
    }

    /// Notes what the test `name` does, and prints it if the test panics.
    pub fn trace(&self, name: &str) -> TrailGuard {
        let mut trail = self.trail.lock().expect("no panic while it was locked");
        trail.test = name.to_owned();
        drop(trail);
        TrailGuard::new(Arc::clone(&self.trail))
    }
}

impl<D, C> Deref for TestDb<D, C> {
    type Target = D;
    fn deref(&self) -> &D {
        &self.db
    }
}

impl<D, C> DerefMut for TestDb<D, C> {
    fn deref_mut(&mut self) -> &mut D {
        &mut self.db
    }
}
