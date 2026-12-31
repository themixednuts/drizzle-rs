//! Keeping triggers across SQLite table rebuilds.
//!
//! SQLite cannot make most changes to a table in place, so a migration
//! creates the new table, copies the rows, drops the old table and renames
//! the new one. Dropping the old table drops its triggers with it, and a
//! trigger on another table that mentions the old one makes the rename fail.
//! Neither the schema nor its snapshot knows about triggers, so only the
//! executor, which has the live database, can put them back.
//!
//! [`SqliteMigrationExecution::trigger_guard`] says whether a migration needs
//! this and at which statement; [`TriggerGuard::save`] turns the triggers
//! read at that point ([`TRIGGERS_QUERY`]) into the statements that drop them
//! first and create them again last.
//!
//! [`SqliteMigrationExecution::trigger_guard`]: crate::SqliteMigrationExecution::trigger_guard

use super::diff::view_mentions_table;
use super::statements::quote_ident;
use super::table_sql::leading_identifiers;
use std::collections::BTreeSet;

/// Reads every trigger as `(name, table, sql)`, the columns of
/// [`LiveTrigger`].
pub const TRIGGERS_QUERY: &str =
    "SELECT name, tbl_name, sql FROM sqlite_master WHERE type = 'trigger' ORDER BY rowid";

/// A trigger in the live database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTrigger {
    /// Trigger name.
    pub name: String,
    /// Table or view the trigger is on.
    pub table: String,
    /// Its `CREATE TRIGGER` statement.
    pub sql: String,
}

/// Where a migration rebuilds tables or views, and which.
///
/// See [`SqliteMigrationExecution::trigger_guard`](crate::SqliteMigrationExecution::trigger_guard).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerGuard {
    index: usize,
    /// Tables and views dropped and put back, lowercase.
    rebuilt: BTreeSet<String>,
    /// Tables and views the migration leaves dropped, lowercase.
    dropped: BTreeSet<String>,
    /// Triggers the migration creates or drops itself, lowercase.
    managed: BTreeSet<String>,
}

/// Statements that carry triggers over a rebuild.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedTriggers {
    /// Run before the statement at [`TriggerGuard::index`].
    pub drops: Vec<String>,
    /// Run after the migration's last statement.
    pub restores: Vec<String>,
}

/// What one statement does to a table, view or trigger.
enum Change {
    CreateTable(String),
    DropTable(String),
    RenameTable(String, String),
    CreateView(String),
    DropView(String),
    Trigger(String),
}

/// Reads the statement's object and what happens to it. `None` for every
/// other statement.
fn change(statement: &str) -> Option<Change> {
    let words = leading_identifiers(statement, 12);
    let mut words = words.iter().map(String::as_str).peekable();
    let is = |word: Option<&&str>, expected: &str| {
        word.is_some_and(|word| word.eq_ignore_ascii_case(expected))
    };
    let verb = words.next()?.to_ascii_uppercase();
    if is(words.peek(), "TEMP") || is(words.peek(), "TEMPORARY") {
        return None;
    }
    let kind = words.next()?.to_ascii_uppercase();
    if is(words.peek(), "IF") {
        words.next();
        if is(words.peek(), "NOT") {
            words.next();
        }
        words.next();
    }
    let mut name = words.next()?.to_ascii_lowercase();
    // `main.users`: the dot is a word of its own.
    if is(words.peek(), ".") {
        words.next();
        name = words.next()?.to_ascii_lowercase();
    }
    match (verb.as_str(), kind.as_str()) {
        ("CREATE", "TABLE") => Some(Change::CreateTable(name)),
        ("DROP", "TABLE") => Some(Change::DropTable(name)),
        ("CREATE", "VIEW") => Some(Change::CreateView(name)),
        ("DROP", "VIEW") => Some(Change::DropView(name)),
        ("CREATE" | "DROP", "TRIGGER") => Some(Change::Trigger(name)),
        ("ALTER", "TABLE") if is(words.next().as_ref(), "RENAME") => {
            if !is(words.next().as_ref(), "TO") {
                return None;
            }
            Some(Change::RenameTable(
                name,
                words.next()?.to_ascii_lowercase(),
            ))
        }
        _ => None,
    }
}

impl TriggerGuard {
    /// Reads `statements` for a table replaced by one the migration creates,
    /// or a view dropped and created again.
    pub(crate) fn new<'s>(statements: impl Iterator<Item = &'s str>) -> Option<Self> {
        let mut created = BTreeSet::new();
        let mut rebuilt = BTreeSet::new();
        let mut managed = BTreeSet::new();
        // Dropped and not (yet) put back, with the statement that did it.
        let mut dropped = std::collections::BTreeMap::new();
        let mut first = None;
        for (index, statement) in statements.enumerate() {
            let put_back = match change(statement) {
                Some(Change::CreateTable(name)) => {
                    // Not a rebuild: the old table's rows are gone, and with
                    // them whatever its triggers were for.
                    dropped.remove(&name);
                    created.insert(name);
                    None
                }
                Some(Change::RenameTable(from, to)) if created.contains(&from) => Some(to),
                Some(Change::RenameTable(_, to)) => {
                    dropped.remove(&to);
                    None
                }
                Some(Change::CreateView(name)) => Some(name),
                Some(Change::DropTable(name) | Change::DropView(name)) => {
                    dropped.entry(name).or_insert(index);
                    None
                }
                Some(Change::Trigger(name)) => {
                    managed.insert(name);
                    None
                }
                None => None,
            };
            if let Some(name) = put_back
                && let Some(at) = dropped.remove(&name)
            {
                first = Some(first.map_or(at, |first: usize| first.min(at)));
                rebuilt.insert(name);
            }
        }
        first.map(|index| Self {
            index,
            rebuilt,
            dropped: dropped.into_keys().collect(),
            managed,
        })
    }

    /// Position, in
    /// [`SqliteMigrationExecution::statements`](crate::SqliteMigrationExecution::statements),
    /// of the first statement that drops something the migration puts back.
    /// Read the live triggers right before it: earlier statements may rename
    /// the tables and columns they mention.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Statements that carry the affected triggers over the rebuild.
    ///
    /// A trigger is affected when it is on a rebuilt table or view, or its
    /// body mentions one. A trigger the migration creates or drops itself,
    /// and one whose table it drops for good, is left alone. A restored
    /// trigger that no longer fits (it reads a column the rebuild removed)
    /// fails the migration instead of failing every later write. Turso does not
    /// make that check, so there the later write fails.
    #[must_use]
    pub fn save(&self, live: &[LiveTrigger]) -> SavedTriggers {
        let affected = |trigger: &&LiveTrigger| {
            let table = trigger.table.to_ascii_lowercase();
            !self.managed.contains(&trigger.name.to_ascii_lowercase())
                && !self.dropped.contains(&table)
                && (self.rebuilt.contains(&table)
                    || self
                        .rebuilt
                        .iter()
                        .any(|name| view_mentions_table(&trigger.sql, name)))
        };
        let mut saved = SavedTriggers::default();
        for trigger in live.iter().filter(affected) {
            saved
                .drops
                .push(format!("DROP TRIGGER {};", quote_ident(&trigger.name)));
            saved.restores.push(trigger.sql.clone());
        }
        if !saved.restores.is_empty() {
            // `CREATE TRIGGER` does not check the columns it names. SQLite
            // checks every trigger when a table is renamed.
            saved.restores.extend(
                [
                    "CREATE TABLE `__drizzle_trigger_check` (`x` INTEGER);",
                    "ALTER TABLE `__drizzle_trigger_check` RENAME TO `__drizzle_trigger_checked`;",
                    "DROP TABLE `__drizzle_trigger_checked`;",
                ]
                .map(String::from),
            );
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REBUILD: [&str; 4] = [
        "CREATE TABLE `__new_users` (`id` INTEGER PRIMARY KEY);",
        "-- WARNING: a comment\nINSERT INTO `__new_users`(`id`) SELECT `id` FROM `users`;",
        "DROP TABLE `users`;",
        "ALTER TABLE `__new_users` RENAME TO `users`;",
    ];

    fn trigger(name: &str, table: &str, body: &str) -> LiveTrigger {
        LiveTrigger {
            name: name.to_string(),
            table: table.to_string(),
            sql: format!("CREATE TRIGGER {name} AFTER INSERT ON {table} BEGIN {body}; END"),
        }
    }

    fn restored(statements: &[&str], live: &[LiveTrigger]) -> Vec<String> {
        TriggerGuard::new(statements.iter().copied())
            .expect("rebuild")
            .save(live)
            .restores
            .into_iter()
            .filter(|sql| sql.starts_with("CREATE TRIGGER"))
            .collect()
    }

    #[test]
    fn saves_triggers_on_and_about_a_rebuilt_table() {
        let live = [
            trigger("on_it", "Users", "SELECT 1"),
            trigger("about_it", "posts", "UPDATE users SET id = 1"),
            trigger("unrelated", "posts", "UPDATE users_log SET id = 1"),
        ];
        let guard = TriggerGuard::new(REBUILD.into_iter()).expect("rebuild");
        assert_eq!(guard.index(), 2);
        let saved = guard.save(&live);
        assert_eq!(
            saved.drops,
            ["DROP TRIGGER `on_it`;", "DROP TRIGGER `about_it`;"]
        );
        assert_eq!(
            restored(&REBUILD, &live),
            [live[0].sql.clone(), live[1].sql.clone()]
        );
        assert_eq!(guard.save(&live[2..]), SavedTriggers::default());
    }

    #[test]
    fn recreated_views_keep_their_triggers() {
        let statements = [
            "DROP VIEW IF EXISTS [Active];",
            "CREATE VIEW \"active\" AS SELECT 1;",
        ];
        let live = [trigger("on_view", "active", "SELECT 1")];
        assert_eq!(restored(&statements, &live), [live[0].sql.clone()]);
    }

    #[test]
    fn other_statements_need_no_guard() {
        for statements in [
            &["DROP TABLE users;"][..],
            &["CREATE TABLE users (id INTEGER);"],
            &["ALTER TABLE users ADD COLUMN x;"],
            &["ALTER TABLE a RENAME COLUMN x TO y;"],
            // Another table takes the name; nothing was rebuilt.
            &["DROP TABLE users;", "ALTER TABLE people RENAME TO users;"],
            &["DROP TABLE users;", "CREATE TABLE users (id INTEGER);"],
        ] {
            assert_eq!(TriggerGuard::new(statements.iter().copied()), None);
        }
    }

    #[test]
    fn triggers_the_migration_handles_are_left_alone() {
        let live = [
            trigger("on_it", "users", "SELECT 1"),
            trigger("gone", "users", "SELECT 1"),
            trigger("on_dropped", "posts", "UPDATE users SET id = 1"),
        ];
        let mut statements = REBUILD.to_vec();
        statements.extend([
            "CREATE TRIGGER IF NOT EXISTS main.on_it AFTER INSERT ON users BEGIN SELECT 2; END;",
            "DROP TRIGGER IF EXISTS gone;",
            "DROP TABLE posts;",
        ]);
        assert!(restored(&statements, &live).is_empty());
    }
}
