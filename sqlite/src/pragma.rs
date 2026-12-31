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
//! and `db.pragma(..)` returns its rows as [`SQLiteRow`]s.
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
use crate::row::SQLiteRow;
use crate::values::SQLiteValue;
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

/// How the file shrinks when content is deleted.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_auto_vacuum)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoVacuum {
    /// Deleted pages stay in the file for reuse. The default.
    None,

    /// Every commit returns unused pages to the file system.
    Full,

    /// Unused pages are returned when [`Pragma::IncrementalVacuum`] runs.
    Incremental,
}

/// How the rollback journal works.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_mode)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalMode {
    /// Deletes the rollback journal at the end of each transaction. The default.
    Delete,

    /// Truncates the rollback journal to zero length instead of deleting it.
    Truncate,

    /// Keeps the rollback journal and overwrites its header with zeros.
    Persist,

    /// Keeps the rollback journal in memory. A crash during a transaction can
    /// corrupt the database.
    Memory,

    /// Appends changes to a write-ahead log, so readers and one writer do not block
    /// each other.
    Wal,

    /// Writes no journal. `ROLLBACK` does not work, and a crash can corrupt the
    /// database.
    Off,
}

/// How often `SQLite` waits for writes to reach the disk.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_synchronous)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synchronous {
    /// Never syncs. A power loss can corrupt the database.
    Off,

    /// Syncs at the most critical moments. In WAL mode a power loss can undo the
    /// last commits but cannot corrupt the database.
    Normal,

    /// Syncs before every commit completes. The default.
    Full,

    /// Like `Full`, and also syncs the directory after deleting a rollback journal.
    Extra,
}

/// Where temporary tables and indexes are kept.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempStore {
    /// Uses the place `SQLite` was compiled to use, normally files.
    Default,

    /// Keeps temporary tables and indexes in a file.
    File,

    /// Keeps temporary tables and indexes in memory.
    Memory,
}

/// How long a connection keeps its file locks.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_locking_mode)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockingMode {
    /// Releases the file locks at the end of each transaction. The default.
    Normal,

    /// Keeps the file locks, so no other connection can use the database.
    Exclusive,
}

/// Whether deleted content is overwritten.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_secure_delete)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecureDelete {
    /// Leaves deleted content in the file until it is overwritten.
    Off,

    /// Overwrites deleted content with zeros.
    On,

    /// Overwrites deleted content only where that needs no extra writes.
    Fast,
}

/// The text encoding of a database, fixed once it has content.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_encoding)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8. The default.
    Utf8,

    /// UTF-16, little-endian.
    Utf16Le,

    /// UTF-16, big-endian.
    Utf16Be,
}

/// Whether a transaction may write dirty pages to the file before it commits.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_spill)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSpill {
    /// Turns spilling on or off.
    Enabled(bool),

    /// Turns spilling on once the cache holds this many pages.
    Pages(i32),
}

/// How much of the WAL file a checkpoint copies.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_checkpoint)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalCheckpointMode {
    /// Copies what it can without waiting for readers or writers.
    Passive,
    /// Waits for writers, then copies the whole log.
    Full,
    /// Like `Full`, and waits for readers, so the next writer starts the log from
    /// the beginning.
    Restart,
    /// Like `Restart`, and truncates the log file to zero bytes.
    Truncate,
    /// Copies nothing and only reports the log's size.
    Noop,
}

/// Values for [`Pragma::WritableSchema`]. Misuse can corrupt the database.
///
/// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_writable_schema)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritableSchema {
    /// Allows or forbids writes to `sqlite_schema`.
    Enabled(bool),
    /// Forbids the writes and reads the schema again.
    Reset,
}

/// A `SQLite` PRAGMA statement.
///
/// Variants are grouped as settings, read-only queries, maintenance
/// commands, and per-table queries. A setting variant renders an assignment
/// (`PRAGMA cache_size = -2000`); to read a setting's current value, use
/// [`Pragma::query`]. Table, index and directory names are quoted.
///
/// # Examples
///
/// ```
/// # use drizzle_sqlite::pragma::Pragma;
/// # use drizzle_core::ToSQL;
/// let pragma = Pragma::CacheSize(-2000);
/// assert_eq!(pragma.to_sql().sql(), "PRAGMA cache_size = -2000");
///
/// let pragma = Pragma::IntegrityCheck(Some("users"));
/// assert_eq!(pragma.to_sql().sql(), r#"PRAGMA integrity_check("users")"#);
///
/// let pragma = Pragma::Optimize(Some(0x10002));
/// assert_eq!(pragma.to_sql().sql(), "PRAGMA optimize(65538)");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pragma {
    // Read/Write Configuration Pragmas
    /// Sets the application ID in the database header.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_application_id)
    ApplicationId(i32),

    /// Sets the auto-vacuum mode.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_auto_vacuum)
    AutoVacuum(AutoVacuum),

    /// Sets the page cache size: pages if positive, KiB if negative.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_size)
    CacheSize(i32),

    /// Turns foreign key enforcement on or off.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_keys)
    ForeignKeys(bool),

    /// Sets the journal mode.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_mode)
    JournalMode(JournalMode),

    /// Sets the WAL size in pages that starts an automatic checkpoint.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_autocheckpoint)
    WalAutocheckpoint(i32),

    /// Sets how often `SQLite` syncs writes to disk.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_synchronous)
    Synchronous(Synchronous),

    /// Sets where temporary tables and indexes are kept.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store)
    TempStore(TempStore),

    /// Sets the connection's locking mode.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_locking_mode)
    LockingMode(LockingMode),

    /// Sets whether deleted content is overwritten.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_secure_delete)
    SecureDelete(SecureDelete),

    /// Sets the user version in the database header.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_user_version)
    UserVersion(i32),

    /// Sets the text encoding used by the database.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_encoding)
    Encoding(Encoding),

    /// Sets the database page size in bytes.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_page_size)
    PageSize(i32),

    /// Sets the most bytes of the file read through memory-mapped I/O.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_mmap_size)
    MmapSize(i64),

    /// Allows or forbids triggers to fire themselves.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_recursive_triggers)
    RecursiveTriggers(bool),

    /// Sets how many rows `ANALYZE` reads per index; `0` reads them all.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_analysis_limit)
    AnalysisLimit(i32),

    /// Allows or forbids the query planner to build temporary indexes.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_automatic_index)
    AutomaticIndex(bool),

    /// Sets how long to wait for a locked database, in milliseconds.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_busy_timeout)
    BusyTimeout(i32),

    /// Sets when a transaction may write dirty pages before it commits.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cache_spill)
    CacheSpill(CacheSpill),

    /// Sets `case_sensitive_like` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_case_sensitive_like)
    CaseSensitiveLike(bool),

    /// Turns extra corruption checks of pages on or off.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_cell_size_check)
    CellSizeCheck(bool),

    /// Turns `F_FULLFSYNC` during checkpoints on or off (macOS only).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_checkpoint_fullfsync)
    CheckpointFullFsync(bool),

    /// Sets `count_changes` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_count_changes)
    CountChanges(bool),

    /// Sets `data_store_directory` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_data_store_directory)
    DataStoreDirectory(&'static str),

    /// Sets `default_cache_size` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_default_cache_size)
    DefaultCacheSize(i32),

    /// Leaves the foreign key checks of the current transaction until it commits.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_defer_foreign_keys)
    DeferForeignKeys(bool),

    /// Sets `empty_result_callbacks` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_empty_result_callbacks)
    EmptyResultCallbacks(bool),

    /// Sets `full_column_names` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_full_column_names)
    FullColumnNames(bool),

    /// Turns `F_FULLFSYNC` on or off (macOS only).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_fullfsync)
    FullFsync(bool),

    /// Sets the most heap `SQLite` may allocate, in bytes; `0` is no limit.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_hard_heap_limit)
    HardHeapLimit(i64),

    /// Turns the skipping of `CHECK` constraints on or off.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_ignore_check_constraints)
    IgnoreCheckConstraints(bool),

    /// Sets the size in bytes a journal or WAL file is truncated to; `-1` is no
    /// limit.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_journal_size_limit)
    JournalSizeLimit(i64),

    /// Sets `legacy_alter_table`.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_legacy_alter_table)
    LegacyAlterTable(bool),

    /// Reads `legacy_file_format` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_legacy_file_format)
    LegacyFileFormat,

    /// Sets the most pages the database may grow to.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_max_page_count)
    MaxPageCount(i32),

    /// Allows or forbids the connection to change the database.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_query_only)
    QueryOnly(bool),

    /// Turns shared-cache reads that ignore other connections' locks on or off.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_read_uncommitted)
    ReadUncommitted(bool),

    /// Turns the reverse order of `SELECT`s without `ORDER BY` on or off.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_reverse_unordered_selects)
    ReverseUnorderedSelects(bool),

    /// Sets `schema_version`. Misuse can corrupt the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_schema_version)
    SchemaVersion(i32),

    /// Sets `short_column_names` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_short_column_names)
    ShortColumnNames(bool),

    /// Sets the heap size in bytes past which `SQLite` frees memory; `0` is no
    /// limit.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_soft_heap_limit)
    SoftHeapLimit(i64),

    /// Sets `temp_store_directory` (deprecated).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_temp_store_directory)
    TempStoreDirectory(&'static str),

    /// Sets the most helper threads a statement may start.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_threads)
    Threads(i32),

    /// Allows or forbids schemas to use functions and virtual tables not marked
    /// safe.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_trusted_schema)
    TrustedSchema(bool),

    /// Sets `writable_schema`. Misuse can corrupt the database
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_writable_schema)
    WritableSchema(WritableSchema),

    /// Sets `parser_trace` (requires `SQLITE_DEBUG`).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_parser_trace)
    ParserTrace(bool),

    /// Sets `vdbe_addoptrace` (requires `SQLITE_DEBUG`).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_addoptrace)
    VdbeAddoptrace(bool),

    /// Sets `vdbe_debug` (requires `SQLITE_DEBUG`).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_debug)
    VdbeDebug(bool),

    /// Sets `vdbe_listing` (requires `SQLITE_DEBUG`).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_listing)
    VdbeListing(bool),

    /// Sets `vdbe_trace` (requires `SQLITE_DEBUG`).
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_vdbe_trace)
    VdbeTrace(bool),

    // Read-Only Query Pragmas
    /// Lists the collations.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_collation_list)
    CollationList,

    /// Lists the options `SQLite` was compiled with.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_compile_options)
    CompileOptions,

    /// Lists the attached databases.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_database_list)
    DatabaseList,

    /// Lists the SQL functions.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_function_list)
    FunctionList,

    /// Lists the tables and views.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_list)
    TableList,

    /// Lists a table's columns, hidden and generated ones included.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_xinfo)
    TableXInfo(&'static str),

    /// Lists the virtual table modules.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_module_list)
    ModuleList,

    /// Reads a number that changes when another connection commits.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_data_version)
    DataVersion,

    /// Reads the number of unused pages in the file.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_freelist_count)
    FreelistCount,

    /// Reads the number of pages in the file.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_page_count)
    PageCount,

    /// Lists the PRAGMAs.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_pragma_list)
    PragmaList,

    /// Reads statistics about tables and indexes. For testing `SQLite` only.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_stats)
    Stats,

    // Utility Pragmas
    /// Returns up to this many unused pages to the file system, or all of them.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_incremental_vacuum)
    IncrementalVacuum(Option<i32>),

    /// Frees as much memory as possible.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_shrink_memory)
    ShrinkMemory,

    /// Copies the WAL file into the database. `None` is a passive checkpoint.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_wal_checkpoint)
    WalCheckpoint(Option<WalCheckpointMode>),

    /// Looks for corruption in one table, or in the whole database.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_integrity_check)
    IntegrityCheck(Option<&'static str>),

    /// Like `IntegrityCheck`, but does not compare indexes with their tables.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_quick_check)
    QuickCheck(Option<&'static str>),

    /// Runs `ANALYZE` where it would help. The number is `SQLite`'s bit mask of
    /// options.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_optimize)
    Optimize(Option<u32>),

    /// Finds the rows of one table, or of all, whose foreign keys match nothing.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_key_check)
    ForeignKeyCheck(Option<&'static str>),

    // Table-specific Pragmas
    /// Lists a table's columns, without hidden and generated ones.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_table_info)
    TableInfo(&'static str),

    /// Lists a table's indexes.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_list)
    IndexList(&'static str),

    /// Lists an index's key columns.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_info)
    IndexInfo(&'static str),

    /// Lists all of an index's columns, with their sort order and collation.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_index_xinfo)
    IndexXInfo(&'static str),

    /// Lists a table's foreign keys.
    ///
    /// [SQLite Documentation](https://sqlite.org/pragma.html#pragma_foreign_key_list)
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
    type Output = Vec<SQLiteRow>;

    fn query_sql(&self) -> String {
        self.to_sql().sql()
    }

    fn decode(&self, rows: Vec<SQLiteRow>) -> Result<Vec<SQLiteRow>, DrizzleError> {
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
}
