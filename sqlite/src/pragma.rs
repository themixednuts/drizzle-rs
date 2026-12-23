//! `SQLite` PRAGMA statements.
//!
//! A PRAGMA changes a setting of the `SQLite` library or reads internal data
//! such as table metadata. Run one with `db.pragma(..)`, or `tx.pragma(..)`
//! inside a transaction; the drivers return its typed result.
//!
//! - Settings are constants, such as [`FOREIGN_KEYS`] and [`JOURNAL_MODE`].
//!   Call [`get`](Setting::get) to read one, or [`set`](Setting::set) to change
//!   it and get back the value now in effect.
//! - Everything else is a function, such as [`table_info`] or
//!   [`integrity_check`].
//!
//! ```ignore
//! use drizzle::sqlite::pragma::{self, JournalMode};
//!
//! db.pragma(pragma::FOREIGN_KEYS.set(true))?;
//! let mode: JournalMode = db.pragma(pragma::JOURNAL_MODE.set(JournalMode::Wal))?;
//! for column in db.pragma(pragma::table_info("users"))? {
//!     println!("{} {}", column.name, column.declared_type);
//! }
//! ```
//!
//! Settings belong to one connection, apart from the few `SQLite` stores in the
//! file, such as [`JOURNAL_MODE`] and [`USER_VERSION`]. Set them on each
//! connection you open.
//!
//! [`Pragma`] also lists deprecated and debugging PRAGMAs. It renders to SQL,
//! and `db.pragma(..)` returns its rows as [`PragmaRow`]s.
//!
//! See the [SQLite PRAGMA documentation](https://sqlite.org/pragma.html).
//!
//! # Examples
//!
//! ```
//! use drizzle_core::ToSQL;
//! use drizzle_sqlite::pragma::{self, JournalMode, Pragma};
//!
//! assert_eq!(
//!     pragma::JOURNAL_MODE.set(JournalMode::Wal).to_sql().sql(),
//!     "PRAGMA journal_mode = WAL"
//! );
//! assert_eq!(pragma::USER_VERSION.get().to_sql().sql(), "PRAGMA user_version");
//!
//! assert_eq!(
//!     Pragma::table_info("users").to_sql().sql(),
//!     r#"PRAGMA table_info("users")"#
//! );
//! ```

mod inspect;
mod setting;

pub use inspect::*;
pub use setting::*;

use crate::prelude::*;
use crate::values::{OwnedSQLiteValue, SQLiteValue, SQLiteValueRef};
use drizzle_core::error::DrizzleError;
use drizzle_core::{SQL, ToSQL};

/// Quotes a table or index name.
fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quotes a text value.
fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// One undecoded row returned by a [`Pragma`].
#[derive(Debug, Clone, PartialEq)]
pub struct PragmaRow(Vec<OwnedSQLiteValue>);

impl PragmaRow {
    /// The row's values, in column order.
    #[must_use]
    pub fn values(&self) -> &[OwnedSQLiteValue] {
        &self.0
    }
}

fn value_ref(value: &OwnedSQLiteValue) -> SQLiteValueRef<'_> {
    match value {
        OwnedSQLiteValue::Integer(value) => SQLiteValueRef::Integer(*value),
        OwnedSQLiteValue::Real(value) => SQLiteValueRef::Real(*value),
        OwnedSQLiteValue::Text(value) => SQLiteValueRef::Text(value),
        OwnedSQLiteValue::Blob(value) => SQLiteValueRef::Blob(value),
        OwnedSQLiteValue::Null => SQLiteValueRef::Null,
    }
}

#[cfg(feature = "rusqlite")]
impl TryFrom<&rusqlite::Row<'_>> for PragmaRow {
    type Error = DrizzleError;

    fn try_from(row: &rusqlite::Row<'_>) -> Result<Self, DrizzleError> {
        (0..row.as_ref().column_count())
            .map(|index| Ok(row.get_ref(index)?.into()))
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// libsql and turso have the same row API and the same `Value` variants.
#[cfg(any(feature = "libsql", feature = "turso"))]
macro_rules! pragma_row_from {
    ($driver:ident) => {
        impl TryFrom<&$driver::Row> for PragmaRow {
            type Error = DrizzleError;

            fn try_from(row: &$driver::Row) -> Result<Self, DrizzleError> {
                (0..row.column_count())
                    .map(|index| {
                        Ok(match row.get_value(index)? {
                            $driver::Value::Integer(value) => OwnedSQLiteValue::Integer(value),
                            $driver::Value::Real(value) => OwnedSQLiteValue::Real(value),
                            $driver::Value::Text(value) => OwnedSQLiteValue::Text(value),
                            $driver::Value::Blob(value) => OwnedSQLiteValue::Blob(value.into()),
                            $driver::Value::Null => OwnedSQLiteValue::Null,
                        })
                    })
                    .collect::<Result<_, _>>()
                    .map(Self)
            }
        }
    };
}

#[cfg(feature = "libsql")]
pragma_row_from!(libsql);
#[cfg(feature = "turso")]
pragma_row_from!(turso);

/// The Cloudflare drivers return each row as an object with its columns in
/// order.
#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for PragmaRow {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{Error, IgnoredAny, MapAccess, Visitor};

        struct Columns;

        impl<'de> Visitor<'de> for Columns {
            type Value = PragmaRow;

            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("a row keyed by column name")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<PragmaRow, M::Error> {
                let mut values = Vec::new();
                while let Some((_, value)) = map.next_entry::<IgnoredAny, serde_json::Value>()? {
                    values.push(match value {
                        serde_json::Value::Null => OwnedSQLiteValue::Null,
                        serde_json::Value::Bool(value) => OwnedSQLiteValue::Integer(value.into()),
                        serde_json::Value::String(value) => OwnedSQLiteValue::Text(value),
                        serde_json::Value::Number(number) => {
                            match (number.as_i64(), number.as_f64()) {
                                (Some(value), _) => OwnedSQLiteValue::Integer(value),
                                (None, Some(value)) => OwnedSQLiteValue::Real(value),
                                (None, None) => {
                                    return Err(M::Error::custom("number out of range"));
                                }
                            }
                        }
                        _ => return Err(M::Error::custom("unexpected value in a PRAGMA row")),
                    });
                }
                Ok(PragmaRow(values))
            }
        }

        deserializer.deserialize_map(Columns)
    }
}

/// Auto-vacuum modes for `SQLite` databases
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_auto_vacuum)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoVacuum {
    /// Disable auto-vacuum
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::AutoVacuum;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(AutoVacuum::None.to_sql().sql(), "NONE");
    /// ```
    None,

    /// Enable full auto-vacuum
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::AutoVacuum;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(AutoVacuum::Full.to_sql().sql(), "FULL");
    /// ```
    Full,

    /// Enable incremental auto-vacuum
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::AutoVacuum;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(AutoVacuum::Incremental.to_sql().sql(), "INCREMENTAL");
    /// ```
    Incremental,
}

/// Journal modes for `SQLite` databases
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_mode)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalMode {
    /// Delete journal file after each transaction
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Delete.to_sql().sql(), "DELETE");
    /// ```
    Delete,

    /// Truncate journal file after each transaction
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Truncate.to_sql().sql(), "TRUNCATE");
    /// ```
    Truncate,

    /// Keep journal file persistent
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Persist.to_sql().sql(), "PERSIST");
    /// ```
    Persist,

    /// Store journal in memory
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Memory.to_sql().sql(), "MEMORY");
    /// ```
    Memory,

    /// Write-Ahead Logging mode
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Wal.to_sql().sql(), "WAL");
    /// ```
    Wal,

    /// Disable journaling
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::JournalMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(JournalMode::Off.to_sql().sql(), "OFF");
    /// ```
    Off,
}

/// Synchronous modes for `SQLite` databases
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_synchronous)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synchronous {
    /// No syncing - fastest but least safe
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Synchronous;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Synchronous::Off.to_sql().sql(), "OFF");
    /// ```
    Off,

    /// Sync at critical moments - good balance
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Synchronous;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Synchronous::Normal.to_sql().sql(), "NORMAL");
    /// ```
    Normal,

    /// Sync frequently - safest but slower
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Synchronous;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Synchronous::Full.to_sql().sql(), "FULL");
    /// ```
    Full,

    /// Like FULL with additional syncing
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Synchronous;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Synchronous::Extra.to_sql().sql(), "EXTRA");
    /// ```
    Extra,
}

/// Storage modes for temporary tables and indices
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempStore {
    /// Use default storage mode
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::TempStore;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(TempStore::Default.to_sql().sql(), "DEFAULT");
    /// ```
    Default,

    /// Store temporary tables in files
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::TempStore;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(TempStore::File.to_sql().sql(), "FILE");
    /// ```
    File,

    /// Store temporary tables in memory
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::TempStore;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(TempStore::Memory.to_sql().sql(), "MEMORY");
    /// ```
    Memory,
}

/// Database locking modes
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_locking_mode)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockingMode {
    /// Normal locking mode - allows multiple readers
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::LockingMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(LockingMode::Normal.to_sql().sql(), "NORMAL");
    /// ```
    Normal,

    /// Exclusive locking mode - single connection only
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::LockingMode;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(LockingMode::Exclusive.to_sql().sql(), "EXCLUSIVE");
    /// ```
    Exclusive,
}

/// Secure delete modes for `SQLite`
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_secure_delete)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecureDelete {
    /// Disable secure delete
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::SecureDelete;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(SecureDelete::Off.to_sql().sql(), "OFF");
    /// ```
    Off,

    /// Enable secure delete - overwrite deleted data
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::SecureDelete;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(SecureDelete::On.to_sql().sql(), "ON");
    /// ```
    On,

    /// Fast secure delete - partial overwriting
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::SecureDelete;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(SecureDelete::Fast.to_sql().sql(), "FAST");
    /// ```
    Fast,
}

/// Encoding types for `SQLite` databases
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_encoding)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 encoding
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Encoding;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Encoding::Utf8.to_sql().sql(), "'UTF-8'");
    /// ```
    Utf8,

    /// UTF-16 little endian encoding
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Encoding;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Encoding::Utf16Le.to_sql().sql(), "'UTF-16LE'");
    /// ```
    Utf16Le,

    /// UTF-16 big endian encoding
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Encoding;
    /// # use drizzle_core::ToSQL;
    /// assert_eq!(Encoding::Utf16Be.to_sql().sql(), "'UTF-16BE'");
    /// ```
    Utf16Be,
}

/// Cache spill settings for `SQLite` databases
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_spill)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSpill {
    /// Enable or disable cache spilling
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::CacheSpill;
    /// # use drizzle_core::ToSQL;
    /// let setting = CacheSpill::Enabled(true);
    /// assert_eq!(setting.to_sql().sql(), "ON");
    /// ```
    Enabled(bool),

    /// Set the spill threshold (pages)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::CacheSpill;
    /// # use drizzle_core::ToSQL;
    /// let setting = CacheSpill::Pages(1000);
    /// assert_eq!(setting.to_sql().sql(), "1000");
    /// ```
    Pages(i32),
}

/// WAL checkpoint modes
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_checkpoint)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalCheckpointMode {
    /// Passive checkpoint
    Passive,
    /// Full checkpoint
    Full,
    /// Restart checkpoint
    Restart,
    /// Truncate checkpoint
    Truncate,
    /// No checkpoint; only reports the WAL status
    Noop,
}

/// Values for [`Pragma::WritableSchema`]. Misuse can corrupt the database.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_writable_schema)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritableSchema {
    /// Enable or disable writable schema mode
    Enabled(bool),
    /// Reset the `writable_schema` setting
    Reset,
}

/// A `SQLite` PRAGMA statement.
///
/// Variants are grouped as settings, read-only queries, maintenance
/// commands, and per-table queries. A setting variant renders an assignment
/// (`PRAGMA cache_size = -2000`); to read a setting's current value, use
/// [`Pragma::query`]. Names passed to variants (tables, indexes,
/// directories) are not quoted or escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pragma {
    // Read/Write Configuration Pragmas
    /// Sets the 32-bit signed big-endian application ID
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_application_id)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::ApplicationId(12345);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA application_id = 12345");
    /// ```
    ApplicationId(i32),

    /// Sets the auto-vacuum mode
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_auto_vacuum)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, AutoVacuum};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::AutoVacuum(AutoVacuum::Full);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA auto_vacuum = FULL");
    /// ```
    AutoVacuum(AutoVacuum),

    /// Sets the suggested page cache size: pages if positive, KiB if negative
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_size)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::CacheSize(-2000);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA cache_size = -2000");
    /// ```
    CacheSize(i32),

    /// Turns foreign key enforcement on or off
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_keys)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::ForeignKeys(true);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA foreign_keys = ON");
    ///
    /// let pragma = Pragma::ForeignKeys(false);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA foreign_keys = OFF");
    /// ```
    ForeignKeys(bool),

    /// Sets the journal mode for databases
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_mode)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, JournalMode};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::JournalMode(JournalMode::Wal);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA journal_mode = WAL");
    /// ```
    JournalMode(JournalMode),

    /// Sets the WAL auto-checkpoint threshold (pages)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_autocheckpoint)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::WalAutocheckpoint(1000);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA wal_autocheckpoint = 1000");
    /// ```
    WalAutocheckpoint(i32),

    /// Sets how often `SQLite` syncs writes to disk
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_synchronous)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, Synchronous};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::Synchronous(Synchronous::Normal);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA synchronous = NORMAL");
    /// ```
    Synchronous(Synchronous),

    /// Sets the storage mode used by temporary tables and indices
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, TempStore};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::TempStore(TempStore::Memory);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA temp_store = MEMORY");
    /// ```
    TempStore(TempStore),

    /// Sets the connection's locking mode
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_locking_mode)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, LockingMode};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::LockingMode(LockingMode::Exclusive);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA locking_mode = EXCLUSIVE");
    /// ```
    LockingMode(LockingMode),

    /// Sets the secure-delete setting
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_secure_delete)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, SecureDelete};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::SecureDelete(SecureDelete::Fast);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA secure_delete = FAST");
    /// ```
    SecureDelete(SecureDelete),

    /// Sets the user-version integer
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_user_version)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::UserVersion(42);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA user_version = 42");
    /// ```
    UserVersion(i32),

    /// Sets the text encoding used by the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_encoding)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::{Pragma, Encoding};
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::Encoding(Encoding::Utf8);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA encoding = 'UTF-8'");
    /// ```
    Encoding(Encoding),

    /// Sets the database page size in bytes
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_page_size)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::PageSize(4096);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA page_size = 4096");
    /// ```
    PageSize(i32),

    /// Sets the maximum memory map size
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_mmap_size)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::MmapSize(268435456);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA mmap_size = 268435456");
    /// ```
    MmapSize(i64),

    /// Enable or disable recursive trigger firing
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_recursive_triggers)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::RecursiveTriggers(true);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA recursive_triggers = ON");
    /// ```
    RecursiveTriggers(bool),

    /// Sets the ANALYZE limit
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_analysis_limit)
    AnalysisLimit(i32),

    /// Sets automatic indexing
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_automatic_index)
    AutomaticIndex(bool),

    /// Sets the busy timeout (milliseconds)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_busy_timeout)
    BusyTimeout(i32),

    /// Sets cache spill settings
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_spill)
    CacheSpill(CacheSpill),

    /// Sets `case_sensitive_like` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_case_sensitive_like)
    CaseSensitiveLike(bool),

    /// Enable or disable cell size checking
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cell_size_check)
    CellSizeCheck(bool),

    /// Enable or disable checkpoint fullfsync
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_checkpoint_fullfsync)
    CheckpointFullFsync(bool),

    /// Sets `count_changes` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_count_changes)
    CountChanges(bool),

    /// Sets `data_store_directory` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_data_store_directory)
    DataStoreDirectory(&'static str),

    /// Sets `default_cache_size` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_default_cache_size)
    DefaultCacheSize(i32),

    /// Sets `defer_foreign_keys`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_defer_foreign_keys)
    DeferForeignKeys(bool),

    /// Sets `empty_result_callbacks` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_empty_result_callbacks)
    EmptyResultCallbacks(bool),

    /// Sets `full_column_names` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_full_column_names)
    FullColumnNames(bool),

    /// Sets fullfsync
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_fullfsync)
    FullFsync(bool),

    /// Sets `hard_heap_limit`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_hard_heap_limit)
    HardHeapLimit(i64),

    /// Sets `ignore_check_constraints`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_ignore_check_constraints)
    IgnoreCheckConstraints(bool),

    /// Sets `journal_size_limit`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_size_limit)
    JournalSizeLimit(i64),

    /// Sets `legacy_alter_table`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_legacy_alter_table)
    LegacyAlterTable(bool),

    /// Query `legacy_file_format` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_legacy_file_format)
    LegacyFileFormat,

    /// Sets `max_page_count`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_max_page_count)
    MaxPageCount(i32),

    /// Sets `query_only`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_query_only)
    QueryOnly(bool),

    /// Sets `read_uncommitted`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_read_uncommitted)
    ReadUncommitted(bool),

    /// Sets `reverse_unordered_selects`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_reverse_unordered_selects)
    ReverseUnorderedSelects(bool),

    /// Sets `schema_version`. Misuse can corrupt the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_schema_version)
    SchemaVersion(i32),

    /// Sets `short_column_names` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_short_column_names)
    ShortColumnNames(bool),

    /// Sets `soft_heap_limit`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_soft_heap_limit)
    SoftHeapLimit(i64),

    /// Sets `temp_store_directory` (deprecated)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store_directory)
    TempStoreDirectory(&'static str),

    /// Sets threads
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_threads)
    Threads(i32),

    /// Sets `trusted_schema`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_trusted_schema)
    TrustedSchema(bool),

    /// Sets `writable_schema`. Misuse can corrupt the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_writable_schema)
    WritableSchema(WritableSchema),

    /// Sets `parser_trace` (requires `SQLITE_DEBUG`)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_parser_trace)
    ParserTrace(bool),

    /// Sets `vdbe_addoptrace` (requires `SQLITE_DEBUG`)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_addoptrace)
    VdbeAddoptrace(bool),

    /// Sets `vdbe_debug` (requires `SQLITE_DEBUG`)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_debug)
    VdbeDebug(bool),

    /// Sets `vdbe_listing` (requires `SQLITE_DEBUG`)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_listing)
    VdbeListing(bool),

    /// Sets `vdbe_trace` (requires `SQLITE_DEBUG`)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_trace)
    VdbeTrace(bool),

    // Read-Only Query Pragmas
    /// Return a list of collating sequences
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_collation_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::CollationList;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA collation_list");
    /// ```
    CollationList,

    /// Return compile-time options used when building `SQLite`
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_compile_options)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::CompileOptions;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA compile_options");
    /// ```
    CompileOptions,

    /// Return information about attached databases
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_database_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::DatabaseList;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA database_list");
    /// ```
    DatabaseList,

    /// Return a list of SQL functions
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_function_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::FunctionList;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA function_list");
    /// ```
    FunctionList,

    /// Return information about tables and views in the schema
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::TableList;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA table_list");
    /// ```
    TableList,

    /// Return extended table information including hidden columns
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_xinfo)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::TableXInfo("users");
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA table_xinfo("users")"#);
    /// ```
    TableXInfo(&'static str),

    /// Return a list of available virtual table modules
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_module_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::ModuleList;
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA module_list");
    /// ```
    ModuleList,

    /// Return the `data_version` counter
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_data_version)
    DataVersion,

    /// Return the number of free pages in the database file
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_freelist_count)
    FreelistCount,

    /// Return the page count for the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_page_count)
    PageCount,

    /// Return a list of available pragmas
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_pragma_list)
    PragmaList,

    /// Return statistics (test-only)
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_stats)
    Stats,

    // Utility Pragmas
    /// Perform incremental vacuuming
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_incremental_vacuum)
    IncrementalVacuum(Option<i32>),

    /// Release as much memory as possible
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_shrink_memory)
    ShrinkMemory,

    /// Run a WAL checkpoint
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_checkpoint)
    WalCheckpoint(Option<WalCheckpointMode>),

    /// Perform database integrity check
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_integrity_check)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// // Check entire database
    /// let pragma = Pragma::IntegrityCheck(None);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA integrity_check");
    ///
    /// // Check specific table
    /// let pragma = Pragma::IntegrityCheck(Some("users"));
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA integrity_check("users")"#);
    /// ```
    IntegrityCheck(Option<&'static str>),

    /// Perform faster database integrity check
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_quick_check)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::QuickCheck(None);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA quick_check");
    ///
    /// let pragma = Pragma::QuickCheck(Some("users"));
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA quick_check("users")"#);
    /// ```
    QuickCheck(Option<&'static str>),

    /// Attempt to optimize the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_optimize)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::Optimize(None);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA optimize");
    ///
    /// let pragma = Pragma::Optimize(Some(0x10002));
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA optimize(65538)");
    /// ```
    Optimize(Option<u32>),

    /// Check foreign key constraints for a table
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_key_check)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::ForeignKeyCheck(None);
    /// assert_eq!(pragma.to_sql().sql(), "PRAGMA foreign_key_check");
    ///
    /// let pragma = Pragma::ForeignKeyCheck(Some("orders"));
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA foreign_key_check("orders")"#);
    /// ```
    ForeignKeyCheck(Option<&'static str>),

    // Table-specific Pragmas
    /// Return information about table columns
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_info)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::TableInfo("users");
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA table_info("users")"#);
    /// ```
    TableInfo(&'static str),

    /// Return information about table indexes
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::IndexList("users");
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA index_list("users")"#);
    /// ```
    IndexList(&'static str),

    /// Return information about index columns
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_info)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::IndexInfo("idx_users_email");
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA index_info("idx_users_email")"#);
    /// ```
    IndexInfo(&'static str),

    /// Return extended information about index columns
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_xinfo)
    IndexXInfo(&'static str),

    /// Return foreign key information for a table
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_key_list)
    ///
    /// # Examples
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// # use drizzle_core::ToSQL;
    /// let pragma = Pragma::ForeignKeyList("orders");
    /// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA foreign_key_list("orders")"#);
    /// ```
    ForeignKeyList(&'static str),
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for AutoVacuum {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::None => SQL::raw("NONE"),
            Self::Full => SQL::raw("FULL"),
            Self::Incremental => SQL::raw("INCREMENTAL"),
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for JournalMode {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Delete => SQL::raw("DELETE"),
            Self::Truncate => SQL::raw("TRUNCATE"),
            Self::Persist => SQL::raw("PERSIST"),
            Self::Memory => SQL::raw("MEMORY"),
            Self::Wal => SQL::raw("WAL"),
            Self::Off => SQL::raw("OFF"),
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for Synchronous {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Off => SQL::raw("OFF"),
            Self::Normal => SQL::raw("NORMAL"),
            Self::Full => SQL::raw("FULL"),
            Self::Extra => SQL::raw("EXTRA"),
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for TempStore {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Default => SQL::raw("DEFAULT"),
            Self::File => SQL::raw("FILE"),
            Self::Memory => SQL::raw("MEMORY"),
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for LockingMode {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Normal => SQL::raw("NORMAL"),
            Self::Exclusive => SQL::raw("EXCLUSIVE"),
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for SecureDelete {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Off => SQL::raw("OFF"),
            Self::On => SQL::raw("ON"),
            Self::Fast => SQL::raw("FAST"),
        }
    }
}

impl Encoding {
    const fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf16Be => "UTF-16BE",
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for Encoding {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        SQL::raw(quote_text(self.name()))
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for CacheSpill {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Enabled(enabled) => SQL::raw(if *enabled { "ON" } else { "OFF" }),
            Self::Pages(pages) => SQL::raw(format!("{pages}")),
        }
    }
}

impl WalCheckpointMode {
    const fn name(self) -> &'static str {
        match self {
            Self::Passive => "PASSIVE",
            Self::Full => "FULL",
            Self::Restart => "RESTART",
            Self::Truncate => "TRUNCATE",
            Self::Noop => "NOOP",
        }
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for WalCheckpointMode {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        SQL::raw(self.name())
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for WritableSchema {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        match self {
            Self::Enabled(enabled) => SQL::raw(if *enabled { "ON" } else { "OFF" }),
            Self::Reset => SQL::raw("RESET"),
        }
    }
}

fn bool_pragma<'a>(name: &str, enabled: bool) -> SQL<'a, SQLiteValue<'a>> {
    let suffix = if enabled { "ON" } else { "OFF" };
    SQL::raw(format!("PRAGMA {name} = {suffix}"))
}

/// Handles the utility pragmas where the argument is `Option<T>`.
fn utility_pragma<'a>(pragma: &Pragma) -> Option<SQL<'a, SQLiteValue<'a>>> {
    match pragma {
        Pragma::IncrementalVacuum(pages) => Some(pages.as_ref().map_or_else(
            || SQL::raw("PRAGMA incremental_vacuum"),
            |count| SQL::raw(format!("PRAGMA incremental_vacuum({count})")),
        )),
        Pragma::ShrinkMemory => Some(SQL::raw("PRAGMA shrink_memory")),
        Pragma::WalCheckpoint(mode) => Some(mode.as_ref().map_or_else(
            || SQL::raw("PRAGMA wal_checkpoint"),
            |m| SQL::raw("PRAGMA wal_checkpoint = ").append(m.to_sql()),
        )),
        Pragma::IntegrityCheck(table) => Some(table.as_ref().map_or_else(
            || SQL::raw("PRAGMA integrity_check"),
            |t| SQL::raw(format!("PRAGMA integrity_check({})", quote_name(t))),
        )),
        Pragma::QuickCheck(table) => Some(table.as_ref().map_or_else(
            || SQL::raw("PRAGMA quick_check"),
            |t| SQL::raw(format!("PRAGMA quick_check({})", quote_name(t))),
        )),
        Pragma::Optimize(mask) => Some(mask.as_ref().map_or_else(
            || SQL::raw("PRAGMA optimize"),
            |m| SQL::raw(format!("PRAGMA optimize({m})")),
        )),
        Pragma::ForeignKeyCheck(table) => Some(table.as_ref().map_or_else(
            || SQL::raw("PRAGMA foreign_key_check"),
            |t| SQL::raw(format!("PRAGMA foreign_key_check({})", quote_name(t))),
        )),
        _ => None,
    }
}

impl<'a> ToSQL<'a, SQLiteValue<'a>> for Pragma {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        if let Some(sql) = utility_pragma(self) {
            return sql;
        }
        match self {
            // Read/Write Configuration Pragmas
            Self::ApplicationId(id) => SQL::raw(format!("PRAGMA application_id = {id}")),
            Self::AutoVacuum(mode) => SQL::raw("PRAGMA auto_vacuum = ").append(mode.to_sql()),
            Self::CacheSize(size) => SQL::raw(format!("PRAGMA cache_size = {size}")),
            Self::ForeignKeys(enabled) => bool_pragma("foreign_keys", *enabled),
            Self::JournalMode(mode) => SQL::raw("PRAGMA journal_mode = ").append(mode.to_sql()),
            Self::Synchronous(mode) => SQL::raw("PRAGMA synchronous = ").append(mode.to_sql()),
            Self::WalAutocheckpoint(pages) => {
                SQL::raw(format!("PRAGMA wal_autocheckpoint = {pages}"))
            }
            Self::TempStore(store) => SQL::raw("PRAGMA temp_store = ").append(store.to_sql()),
            Self::LockingMode(mode) => SQL::raw("PRAGMA locking_mode = ").append(mode.to_sql()),
            Self::SecureDelete(mode) => SQL::raw("PRAGMA secure_delete = ").append(mode.to_sql()),
            Self::UserVersion(version) => SQL::raw(format!("PRAGMA user_version = {version}")),
            Self::Encoding(encoding) => SQL::raw("PRAGMA encoding = ").append(encoding.to_sql()),
            Self::PageSize(size) => SQL::raw(format!("PRAGMA page_size = {size}")),
            Self::MmapSize(size) => SQL::raw(format!("PRAGMA mmap_size = {size}")),
            Self::RecursiveTriggers(enabled) => bool_pragma("recursive_triggers", *enabled),
            Self::AnalysisLimit(limit) => SQL::raw(format!("PRAGMA analysis_limit = {limit}")),
            Self::AutomaticIndex(enabled) => bool_pragma("automatic_index", *enabled),
            Self::BusyTimeout(timeout) => SQL::raw(format!("PRAGMA busy_timeout = {timeout}")),
            Self::CacheSpill(setting) => SQL::raw("PRAGMA cache_spill = ").append(setting.to_sql()),
            Self::CaseSensitiveLike(enabled) => bool_pragma("case_sensitive_like", *enabled),
            Self::CellSizeCheck(enabled) => bool_pragma("cell_size_check", *enabled),
            Self::CheckpointFullFsync(enabled) => bool_pragma("checkpoint_fullfsync", *enabled),
            Self::CountChanges(enabled) => bool_pragma("count_changes", *enabled),
            Self::DataStoreDirectory(directory) => SQL::raw(format!(
                "PRAGMA data_store_directory = {}",
                quote_text(directory)
            )),
            Self::DefaultCacheSize(size) => SQL::raw(format!("PRAGMA default_cache_size = {size}")),
            Self::DeferForeignKeys(enabled) => bool_pragma("defer_foreign_keys", *enabled),
            Self::EmptyResultCallbacks(enabled) => bool_pragma("empty_result_callbacks", *enabled),
            Self::FullColumnNames(enabled) => bool_pragma("full_column_names", *enabled),
            Self::FullFsync(enabled) => bool_pragma("fullfsync", *enabled),
            Self::HardHeapLimit(limit) => SQL::raw(format!("PRAGMA hard_heap_limit = {limit}")),
            Self::IgnoreCheckConstraints(enabled) => {
                bool_pragma("ignore_check_constraints", *enabled)
            }
            Self::JournalSizeLimit(limit) => {
                SQL::raw(format!("PRAGMA journal_size_limit = {limit}"))
            }
            Self::LegacyAlterTable(enabled) => bool_pragma("legacy_alter_table", *enabled),
            Self::LegacyFileFormat => SQL::raw("PRAGMA legacy_file_format"),
            Self::MaxPageCount(count) => SQL::raw(format!("PRAGMA max_page_count = {count}")),
            Self::QueryOnly(enabled) => bool_pragma("query_only", *enabled),
            Self::ReadUncommitted(enabled) => bool_pragma("read_uncommitted", *enabled),
            Self::ReverseUnorderedSelects(enabled) => {
                bool_pragma("reverse_unordered_selects", *enabled)
            }
            Self::SchemaVersion(version) => SQL::raw(format!("PRAGMA schema_version = {version}")),
            Self::ShortColumnNames(enabled) => bool_pragma("short_column_names", *enabled),
            Self::SoftHeapLimit(limit) => SQL::raw(format!("PRAGMA soft_heap_limit = {limit}")),
            Self::TempStoreDirectory(directory) => SQL::raw(format!(
                "PRAGMA temp_store_directory = {}",
                quote_text(directory)
            )),
            Self::Threads(threads) => SQL::raw(format!("PRAGMA threads = {threads}")),
            Self::TrustedSchema(enabled) => bool_pragma("trusted_schema", *enabled),
            Self::WritableSchema(mode) => {
                SQL::raw("PRAGMA writable_schema = ").append(mode.to_sql())
            }
            Self::ParserTrace(enabled) => bool_pragma("parser_trace", *enabled),
            Self::VdbeAddoptrace(enabled) => bool_pragma("vdbe_addoptrace", *enabled),
            Self::VdbeDebug(enabled) => bool_pragma("vdbe_debug", *enabled),
            Self::VdbeListing(enabled) => bool_pragma("vdbe_listing", *enabled),
            Self::VdbeTrace(enabled) => bool_pragma("vdbe_trace", *enabled),

            // Read-Only Query Pragmas
            Self::CollationList => SQL::raw("PRAGMA collation_list"),
            Self::CompileOptions => SQL::raw("PRAGMA compile_options"),
            Self::DatabaseList => SQL::raw("PRAGMA database_list"),
            Self::FunctionList => SQL::raw("PRAGMA function_list"),
            Self::TableList => SQL::raw("PRAGMA table_list"),
            Self::TableXInfo(table) => {
                SQL::raw(format!("PRAGMA table_xinfo({})", quote_name(table)))
            }
            Self::ModuleList => SQL::raw("PRAGMA module_list"),
            Self::DataVersion => SQL::raw("PRAGMA data_version"),
            Self::FreelistCount => SQL::raw("PRAGMA freelist_count"),
            Self::PageCount => SQL::raw("PRAGMA page_count"),
            Self::PragmaList => SQL::raw("PRAGMA pragma_list"),
            Self::Stats => SQL::raw("PRAGMA stats"),

            // Utility Pragmas are routed through `utility_pragma` above.
            Self::IncrementalVacuum(_)
            | Self::ShrinkMemory
            | Self::WalCheckpoint(_)
            | Self::IntegrityCheck(_)
            | Self::QuickCheck(_)
            | Self::Optimize(_)
            | Self::ForeignKeyCheck(_) => unreachable!("routed via utility_pragma"),

            // Table-specific Pragmas
            Self::TableInfo(table) => SQL::raw(format!("PRAGMA table_info({})", quote_name(table))),
            Self::IndexList(table) => SQL::raw(format!("PRAGMA index_list({})", quote_name(table))),
            Self::IndexInfo(index) => SQL::raw(format!("PRAGMA index_info({})", quote_name(index))),
            Self::IndexXInfo(index) => {
                SQL::raw(format!("PRAGMA index_xinfo({})", quote_name(index)))
            }
            Self::ForeignKeyList(table) => {
                SQL::raw(format!("PRAGMA foreign_key_list({})", quote_name(table)))
            }
        }
    }
}

impl Sealed for Pragma {}

/// Returns the rows undecoded; the typed constants and functions of this
/// module decode them.
impl PragmaStatement for Pragma {
    type Output = Vec<PragmaRow>;

    fn query_sql(&self) -> String {
        self.to_sql().sql()
    }

    fn decode(&self, rows: Vec<PragmaRow>) -> Result<Vec<PragmaRow>, DrizzleError> {
        Ok(rows)
    }
}

impl Pragma {
    /// Builds `PRAGMA name`, which reads the pragma's current value.
    ///
    /// The constants of this module, such as [`JOURNAL_MODE`], read one into
    /// its own type.
    ///
    /// `pragma_name` is written into the SQL as given; only pass trusted
    /// names.
    ///
    /// # Examples
    ///
    /// ```
    /// # use drizzle_sqlite::pragma::Pragma;
    /// assert_eq!(Pragma::query("journal_mode").sql(), "PRAGMA journal_mode");
    /// ```
    #[must_use]
    pub fn query<'a>(pragma_name: &str) -> SQL<'a, SQLiteValue<'a>> {
        SQL::raw(format!("PRAGMA {pragma_name}"))
    }

    /// Same as [`Pragma::ForeignKeys`].
    #[must_use]
    pub const fn foreign_keys(enabled: bool) -> Self {
        Self::ForeignKeys(enabled)
    }

    /// Same as [`Pragma::JournalMode`].
    #[must_use]
    pub const fn journal_mode(mode: JournalMode) -> Self {
        Self::JournalMode(mode)
    }

    /// Same as [`Pragma::WalAutocheckpoint`].
    #[must_use]
    pub const fn wal_autocheckpoint(pages: i32) -> Self {
        Self::WalAutocheckpoint(pages)
    }

    /// Same as [`Pragma::TableInfo`].
    #[must_use]
    pub const fn table_info(table: &'static str) -> Self {
        Self::TableInfo(table)
    }

    /// Same as [`Pragma::IndexList`].
    #[must_use]
    pub const fn index_list(table: &'static str) -> Self {
        Self::IndexList(table)
    }

    /// Same as [`Pragma::ForeignKeyList`].
    #[must_use]
    pub const fn foreign_key_list(table: &'static str) -> Self {
        Self::ForeignKeyList(table)
    }

    /// Same as [`Pragma::IntegrityCheck`].
    #[must_use]
    pub const fn integrity_check(table: Option<&'static str>) -> Self {
        Self::IntegrityCheck(table)
    }

    /// Same as [`Pragma::ForeignKeyCheck`].
    #[must_use]
    pub const fn foreign_key_check(table: Option<&'static str>) -> Self {
        Self::ForeignKeyCheck(table)
    }

    /// Same as [`Pragma::TableXInfo`].
    #[must_use]
    pub const fn table_xinfo(table: &'static str) -> Self {
        Self::TableXInfo(table)
    }

    /// Same as [`Pragma::Encoding`].
    #[must_use]
    pub const fn encoding(encoding: Encoding) -> Self {
        Self::Encoding(encoding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_query_pragma_helper() {
        // Test the static query helper function - not covered in doc tests
        assert_eq!(Pragma::query("foreign_keys").sql(), "PRAGMA foreign_keys");
        assert_eq!(Pragma::query("custom_pragma").sql(), "PRAGMA custom_pragma");
    }

    #[test]
    fn test_convenience_constructor_integration() {
        // Test that convenience constructors work the same as direct construction
        assert_eq!(
            Pragma::foreign_keys(true).to_sql().sql(),
            Pragma::ForeignKeys(true).to_sql().sql()
        );
        assert_eq!(
            Pragma::table_info("users").to_sql().sql(),
            Pragma::TableInfo("users").to_sql().sql()
        );
        assert_eq!(
            Pragma::encoding(Encoding::Utf8).to_sql().sql(),
            Pragma::Encoding(Encoding::Utf8).to_sql().sql()
        );
    }

    /// Cloudflare returns rows as objects; PRAGMA rows are read by position.
    #[cfg(feature = "serde")]
    #[test]
    fn object_rows_keep_their_column_order() {
        let rows: Vec<PragmaRow> = serde_json::from_str(
            r#"[{"cid":0,"name":"id","type":"INTEGER","notnull":1,"dflt_value":null,"pk":1}]"#,
        )
        .unwrap();
        let columns = table_info("users").decode(rows).unwrap();
        assert_eq!((columns[0].position, &*columns[0].name), (0, "id"));
        assert_eq!(
            (columns[0].not_null, columns[0].primary_key),
            (true, Some(1))
        );
        assert_eq!(columns[0].default, None);
    }
}
