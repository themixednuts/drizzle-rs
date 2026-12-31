//! The statements that a test ran, which are printed when it fails.

use std::cell::RefCell;
use std::fmt::{self, Debug, Display, Formatter};
use std::sync::{Arc, Mutex, Once};

use drizzle::core::{SQLParam, ToSQL};

/// A statement that a test ran.
#[derive(Clone, Debug)]
pub struct Statement {
    /// The Rust code that ran it.
    pub source: String,
    pub sql: String,
    pub params: String,
    pub error: Option<String>,
}

/// What a test did so far.
#[derive(Debug, Default)]
pub struct Trail {
    pub test: String,
    pub driver: &'static str,
    /// The statements that made the tables.
    pub ddl: Vec<String>,
    pub statements: Vec<Statement>,
}

impl Display for Trail {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        writeln!(f, "test `{}` with {}", self.test, self.driver)?;
        writeln!(f, "\nschema:")?;
        for ddl in &self.ddl {
            writeln!(f, "{}", indent(ddl))?;
        }
        writeln!(f, "\nstatements:")?;
        for (index, statement) in self.statements.iter().enumerate() {
            let status = if statement.error.is_some() {
                "failed"
            } else {
                "ok"
            };
            writeln!(f, "#{} ({status}) {}", index + 1, statement.source)?;
            if !statement.sql.is_empty() {
                writeln!(f, "{}", indent(&statement.sql))?;
                writeln!(f, "    params: {}", statement.params)?;
            }
            if let Some(error) = &statement.error {
                writeln!(f, "    error: {error}")?;
            }
        }
        Ok(())
    }
}

fn indent(text: &str) -> String {
    let lines = text.lines().map(|line| format!("    {line}"));
    lines.collect::<Vec<_>>().join("\n")
}

pub type SharedTrail = Arc<Mutex<Trail>>;

thread_local! {
    /// The trail of the test on this thread. Tests run on one thread from
    /// start to end, the asynchronous ones too: `#[tokio::test]` has a
    /// runtime with the current thread only.
    static CURRENT: RefCell<Option<SharedTrail>> = const { RefCell::new(None) };
}

/// Notes the statements of the test, and prints them if it panics before this
/// is dropped.
pub struct TrailGuard(SharedTrail);

impl TrailGuard {
    pub fn new(trail: SharedTrail) -> Self {
        // One hook for the process, which finds the test's own trail: tests
        // that each set a hook would take the hooks of others.
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                CURRENT.with(|current| {
                    // Neither may panic or wait, in case the panic is from
                    // code that has them.
                    if let Ok(current) = current.try_borrow()
                        && let Some(trail) = &*current
                        && let Ok(trail) = trail.try_lock()
                    {
                        eprintln!("{trail}");
                    }
                });
                previous(info);
            }));
        });
        CURRENT.set(Some(Arc::clone(&trail)));
        Self(trail)
    }

    /// The SQL and the parameters of a statement.
    pub fn render<'a, V, S>(&self, statement: &S) -> (String, String)
    where
        V: SQLParam + Debug + 'a,
        S: ToSQL<'a, V>,
    {
        let sql = statement.to_sql();
        let params = format!("{:?}", sql.params().collect::<Vec<_>>());
        (sql.sql(), params)
    }

    /// Notes a statement that ran, and gives its result or panics.
    #[track_caller]
    pub fn check<T, E: Display>(
        &self,
        source: &str,
        (sql, params): (String, String),
        result: Result<T, E>,
    ) -> T {
        let (value, error) = match result {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let mut trail = self.0.lock().expect("no panic while it was locked");
        trail.statements.push(Statement {
            source: source.to_owned(),
            sql,
            params,
            error: error.clone(),
        });
        drop(trail);
        value.unwrap_or_else(|| panic!("{source}\nfailed: {}", error.unwrap_or_default()))
    }
}

impl Drop for TrailGuard {
    fn drop(&mut self) {
        CURRENT.set(None);
    }
}
