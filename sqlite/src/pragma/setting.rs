//! Typed settings: constants such as [`FOREIGN_KEYS`] and the statements
//! their `get` and `set` methods build.

use core::fmt;
use core::marker::PhantomData;
use core::time::Duration;

use drizzle_core::error::DrizzleError;
use drizzle_core::{SQL, ToSQL};

use super::{
    AutoVacuum, CacheSpill, Encoding, JournalMode, LockingMode, PragmaRow, SecureDelete,
    Synchronous, TempStore, quote_text,
};
use crate::prelude::*;
use crate::traits::FromSQLiteValue;
use crate::values::SQLiteValue;

mod private {
    pub trait Sealed {}
}
pub(super) use private::Sealed;

/// A PRAGMA the drivers run with `db.pragma(..)`, with the type it returns.
///
/// Built by the constants and functions in [`pragma`](crate::pragma), and
/// implemented for [`Pragma`](super::Pragma), which returns its rows undecoded.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a PRAGMA that can be run",
    note = "call `.get()` or `.set(value)` on a setting, as in `pragma::FOREIGN_KEYS.set(true)`"
)]
pub trait PragmaStatement: Sealed {
    /// What running the PRAGMA returns.
    type Output;

    /// SQL to run first, whose rows are discarded.
    #[doc(hidden)]
    fn setup_sql(&self) -> Option<String> {
        None
    }

    /// SQL whose rows [`decode`](Self::decode) reads.
    #[doc(hidden)]
    fn query_sql(&self) -> String;

    #[doc(hidden)]
    fn decode(&self, rows: Vec<PragmaRow>) -> Result<Self::Output, DrizzleError>;
}

/// A [`PragmaStatement`] that also works inside a transaction.
///
/// SQLite ignores or rejects some settings there: `PRAGMA foreign_keys = ON`
/// inside a transaction does nothing and reports no error. Those settings are
/// marked [`OutsideTransaction`] and do not implement this trait.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be run inside a transaction",
    note = "SQLite may ignore or reject this PRAGMA inside a transaction; run it with `db.pragma(..)` before starting one"
)]
pub trait TransactionPragma: PragmaStatement {}

/// Marks a [`Setting`] that can be changed at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anytime {}

/// Marks a [`Setting`] that SQLite only changes outside a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutsideTransaction {}

/// A setting that can be read and changed, with a value of type `T`.
///
/// The constants in [`pragma`](crate::pragma) list them. `Scope` is
/// [`Anytime`] or [`OutsideTransaction`].
pub struct Setting<T, Scope = Anytime> {
    name: &'static str,
    marker: PhantomData<fn() -> (T, Scope)>,
}

impl<T, Scope> Clone for Setting<T, Scope> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, Scope> Copy for Setting<T, Scope> {}

impl<T, Scope> fmt::Debug for Setting<T, Scope> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Setting").field(&self.name).finish()
    }
}

impl<T, Scope> Setting<T, Scope> {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            marker: PhantomData,
        }
    }

    /// The PRAGMA's name, such as `foreign_keys`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.name
    }
}

impl<T: PragmaValue, Scope> Setting<T, Scope> {
    /// Reads the setting.
    #[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
    pub const fn get(self) -> GetSetting<T> {
        GetSetting {
            name: self.name,
            marker: PhantomData,
        }
    }

    /// Changes the setting and returns the value now in effect.
    ///
    /// SQLite reports no error for a change it does not make, such as
    /// [`JournalMode::Wal`] on an in-memory database. Compare the returned
    /// value when the change must have happened.
    #[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
    pub fn set(self, value: T) -> SetSetting<T, Scope> {
        SetSetting {
            name: self.name,
            value: value.encode(),
            marker: PhantomData,
        }
    }
}

/// Reads one [`Setting`]; made by [`Setting::get`].
pub struct GetSetting<T> {
    pub(super) name: &'static str,
    pub(super) marker: PhantomData<fn() -> T>,
}

/// Changes one [`Setting`]; made by [`Setting::set`].
pub struct SetSetting<T, Scope = Anytime> {
    name: &'static str,
    value: Cow<'static, str>,
    marker: PhantomData<fn() -> (T, Scope)>,
}

impl<T> fmt::Debug for GetSetting<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GetSetting").field(&self.name).finish()
    }
}

impl<T, Scope> fmt::Debug for SetSetting<T, Scope> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetSetting")
            .field("name", &self.name)
            .field("value", &self.value)
            .finish()
    }
}

fn decode_setting<T: PragmaValue>(name: &str, rows: &[PragmaRow]) -> Result<T, DrizzleError> {
    let row = rows.first().ok_or_else(|| {
        DrizzleError::Other(
            format!("PRAGMA {name} returned no value; this SQLite build does not support it")
                .into(),
        )
    })?;
    T::decode(row)
}

impl<T> Sealed for GetSetting<T> {}

impl<T: PragmaValue> PragmaStatement for GetSetting<T> {
    type Output = T;

    fn query_sql(&self) -> String {
        format!("PRAGMA {}", self.name)
    }

    fn decode(&self, rows: Vec<PragmaRow>) -> Result<T, DrizzleError> {
        decode_setting(self.name, &rows)
    }
}

impl<T: PragmaValue> TransactionPragma for GetSetting<T> {}

impl<T, Scope> SetSetting<T, Scope> {
    fn sql(&self) -> String {
        format!("PRAGMA {} = {}", self.name, self.value)
    }
}

impl<T, Scope> Sealed for SetSetting<T, Scope> {}

impl<T: PragmaValue, Scope> PragmaStatement for SetSetting<T, Scope> {
    type Output = T;

    fn setup_sql(&self) -> Option<String> {
        Some(self.sql())
    }

    fn query_sql(&self) -> String {
        format!("PRAGMA {}", self.name)
    }

    fn decode(&self, rows: Vec<PragmaRow>) -> Result<T, DrizzleError> {
        decode_setting(self.name, &rows)
    }
}

impl<T: PragmaValue> TransactionPragma for SetSetting<T, Anytime> {}

impl<'a, T: PragmaValue> ToSQL<'a, SQLiteValue<'a>> for GetSetting<T> {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        SQL::raw(self.query_sql())
    }
}

impl<'a, T, Scope> ToSQL<'a, SQLiteValue<'a>> for SetSetting<T, Scope> {
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        SQL::raw(self.sql())
    }
}

/// A Rust type that a [`Setting`] reads and writes.
pub trait PragmaValue: Sized + Sealed {
    /// Renders the value as it follows `PRAGMA name =`.
    #[doc(hidden)]
    fn encode(&self) -> Cow<'static, str>;

    #[doc(hidden)]
    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError>;
}

impl Sealed for bool {}

impl PragmaValue for bool {
    fn encode(&self) -> Cow<'static, str> {
        Cow::Borrowed(if *self { "ON" } else { "OFF" })
    }

    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
        row.get(0)
    }
}

macro_rules! integer_values {
    ($($ty:ty),+) => {$(
        impl Sealed for $ty {}

        impl PragmaValue for $ty {
            fn encode(&self) -> Cow<'static, str> {
                Cow::Owned(self.to_string())
            }

            fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
                row.get(0)
            }
        }
    )+};
}

integer_values!(i32, u32, i64);

impl Sealed for Duration {}

/// Milliseconds. A duration under one millisecond rounds up to one, because
/// SQLite reads zero as "no timeout", and one past `i32::MAX` milliseconds
/// (24 days) is capped there, because SQLite reads a larger number as zero.
impl PragmaValue for Duration {
    fn encode(&self) -> Cow<'static, str> {
        let millis = self.as_nanos().div_ceil(1_000_000);
        Cow::Owned(i32::try_from(millis).unwrap_or(i32::MAX).to_string())
    }

    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
        row.get::<u32>(0)
            .map(|millis| Self::from_millis(millis.into()))
    }
}

/// How much memory SQLite uses for its page cache.
///
/// `PRAGMA cache_size` takes a positive number of pages or a negative number
/// of kibibytes; this names the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSize {
    /// A number of database pages.
    Pages(u32),
    /// An amount of memory, in units of 1024 bytes.
    Kibibytes(u32),
}

impl Sealed for CacheSize {}

/// Sizes past `i32::MAX` are capped there, the most SQLite accepts.
impl PragmaValue for CacheSize {
    fn encode(&self) -> Cow<'static, str> {
        let cap = |size: u32| i32::try_from(size).unwrap_or(i32::MAX);
        Cow::Owned(match *self {
            Self::Pages(pages) => cap(pages).to_string(),
            Self::Kibibytes(size) => (-cap(size)).to_string(),
        })
    }

    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
        let size: i32 = row.get(0)?;
        Ok(if size < 0 {
            Self::Kibibytes(size.unsigned_abs())
        } else {
            Self::Pages(size.unsigned_abs())
        })
    }
}

impl Sealed for CacheSpill {}

/// Reading returns [`CacheSpill::Pages`] with the threshold in effect when
/// spilling is on.
impl PragmaValue for CacheSpill {
    fn encode(&self) -> Cow<'static, str> {
        match self {
            Self::Enabled(enabled) => enabled.encode(),
            Self::Pages(pages) => pages.encode(),
        }
    }

    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
        Ok(match row.get(0)? {
            0 => Self::Enabled(false),
            pages => Self::Pages(pages),
        })
    }
}

fn unexpected(kind: &str, value: impl fmt::Display) -> DrizzleError {
    DrizzleError::ConversionError(format!("unknown {kind} `{value}`").into())
}

/// Settings SQLite reports by name.
macro_rules! named_values {
    ($($ty:ident { $($variant:ident = $name:literal),+ $(,)? })+) => {$(
        impl Sealed for $ty {}

        impl PragmaValue for $ty {
            fn encode(&self) -> Cow<'static, str> {
                match self { $(Self::$variant => Cow::Borrowed($name)),+ }
            }

            fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
                let name: String = row.get(0)?;
                $(if name.eq_ignore_ascii_case($name) { return Ok(Self::$variant); })+
                Err(unexpected(stringify!($ty), name))
            }
        }
    )+};
}

named_values! {
    JournalMode {
        Delete = "DELETE",
        Truncate = "TRUNCATE",
        Persist = "PERSIST",
        Memory = "MEMORY",
        Wal = "WAL",
        Off = "OFF",
    }
    LockingMode {
        Normal = "NORMAL",
        Exclusive = "EXCLUSIVE",
    }
}

/// Settings SQLite takes by name and reports by number.
macro_rules! numbered_values {
    ($($ty:ident { $($variant:ident = $number:literal $name:literal),+ $(,)? })+) => {$(
        impl Sealed for $ty {}

        impl PragmaValue for $ty {
            fn encode(&self) -> Cow<'static, str> {
                match self { $(Self::$variant => Cow::Borrowed($name)),+ }
            }

            fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
                match row.get::<i64>(0)? {
                    $($number => Ok(Self::$variant),)+
                    number => Err(unexpected(stringify!($ty), number)),
                }
            }
        }
    )+};
}

numbered_values! {
    AutoVacuum {
        None = 0 "NONE",
        Full = 1 "FULL",
        Incremental = 2 "INCREMENTAL",
    }
    Synchronous {
        Off = 0 "OFF",
        Normal = 1 "NORMAL",
        Full = 2 "FULL",
        Extra = 3 "EXTRA",
    }
    TempStore {
        Default = 0 "DEFAULT",
        File = 1 "FILE",
        Memory = 2 "MEMORY",
    }
    SecureDelete {
        Off = 0 "OFF",
        On = 1 "ON",
        Fast = 2 "FAST",
    }
}

impl Sealed for Encoding {}

impl PragmaValue for Encoding {
    fn encode(&self) -> Cow<'static, str> {
        Cow::Owned(quote_text(self.name()))
    }

    fn decode(row: &PragmaRow) -> Result<Self, DrizzleError> {
        let name: String = row.get(0)?;
        [Self::Utf8, Self::Utf16Le, Self::Utf16Be]
            .into_iter()
            .find(|encoding| name.eq_ignore_ascii_case(encoding.name()))
            .ok_or_else(|| unexpected("Encoding", name))
    }
}

macro_rules! settings {
    ($($(#[$doc:meta])* $constant:ident = $name:literal: $ty:ty $(, $scope:ty)?;)+) => {
        $(
            $(#[$doc])*
            #[doc = ""]
            #[doc = concat!("[SQLite documentation](https://sqlite.org/pragma.html#pragma_", $name, ")")]
            pub const $constant: Setting<$ty $(, $scope)?> = Setting::new($name);
        )+
    };
}

settings! {
    /// Rows `ANALYZE` reads per index; `0` reads them all.
    ANALYSIS_LIMIT = "analysis_limit": u32;
    /// The application ID stored in the database header.
    APPLICATION_ID = "application_id": i32;
    /// Whether deleted pages are returned to the file system.
    ///
    /// Moving to or from [`AutoVacuum::None`] on a database that already has
    /// tables takes effect at the next `VACUUM`.
    AUTO_VACUUM = "auto_vacuum": AutoVacuum;
    /// Whether the query planner may build temporary indexes.
    AUTOMATIC_INDEX = "automatic_index": bool;
    /// How long to wait for a locked database before failing with
    /// `SQLITE_BUSY`; zero fails at once.
    BUSY_TIMEOUT = "busy_timeout": Duration;
    /// How much memory the page cache uses.
    CACHE_SIZE = "cache_size": CacheSize;
    /// Whether a transaction may write dirty pages to the file before it
    /// commits.
    CACHE_SPILL = "cache_spill": CacheSpill;
    /// Whether pages are checked for corruption as they are read.
    CELL_SIZE_CHECK = "cell_size_check": bool;
    /// Whether checkpoints use `F_FULLFSYNC` on macOS.
    CHECKPOINT_FULLFSYNC = "checkpoint_fullfsync": bool;
    /// Whether foreign keys are checked at commit instead of after each
    /// statement. SQLite turns it off again at the end of the transaction, so
    /// set it inside one.
    DEFER_FOREIGN_KEYS = "defer_foreign_keys": bool;
    /// The text encoding of the database. It is fixed once the database has
    /// content; setting it later changes nothing.
    ENCODING = "encoding": Encoding;
    /// Whether foreign keys are enforced. SQLite leaves this off for new
    /// connections unless it was built otherwise.
    FOREIGN_KEYS = "foreign_keys": bool, OutsideTransaction;
    /// Whether syncs use `F_FULLFSYNC` on macOS.
    FULLFSYNC = "fullfsync": bool;
    /// The most heap SQLite may allocate, in bytes, for the whole process; `0`
    /// is no limit.
    HARD_HEAP_LIMIT = "hard_heap_limit": i64;
    /// Whether `CHECK` constraints are skipped.
    IGNORE_CHECK_CONSTRAINTS = "ignore_check_constraints": bool;
    /// How the rollback journal works. [`JournalMode::Wal`] stays in effect
    /// when the database is reopened.
    JOURNAL_MODE = "journal_mode": JournalMode, OutsideTransaction;
    /// The size in bytes a journal or WAL file is truncated to after use;
    /// `-1` is no limit.
    JOURNAL_SIZE_LIMIT = "journal_size_limit": i64;
    /// Whether `ALTER TABLE RENAME` leaves references in triggers and views
    /// unchanged, as it did before SQLite 3.26.
    LEGACY_ALTER_TABLE = "legacy_alter_table": bool;
    /// Whether the connection keeps its file locks between transactions.
    LOCKING_MODE = "locking_mode": LockingMode;
    /// The most pages the database may grow to.
    MAX_PAGE_COUNT = "max_page_count": u32;
    /// The most bytes of the file read through memory-mapped I/O; `0` turns it
    /// off.
    MMAP_SIZE = "mmap_size": i64;
    /// The page size in bytes, a power of two from 512 to 65536. It changes at
    /// the next `VACUUM` once the database has content, and not at all in WAL
    /// mode.
    PAGE_SIZE = "page_size": u32;
    /// Whether the connection refuses to change the database.
    QUERY_ONLY = "query_only": bool;
    /// Whether shared-cache reads ignore other connections' locks.
    READ_UNCOMMITTED = "read_uncommitted": bool;
    /// Whether triggers may fire themselves.
    RECURSIVE_TRIGGERS = "recursive_triggers": bool;
    /// Whether `SELECT`s without `ORDER BY` return rows in reverse, to expose
    /// code that depends on their order.
    REVERSE_UNORDERED_SELECTS = "reverse_unordered_selects": bool;
    /// Whether deleted content is overwritten with zeros.
    SECURE_DELETE = "secure_delete": SecureDelete;
    /// The heap size in bytes past which SQLite starts freeing memory, for the
    /// whole process; `0` is no limit.
    SOFT_HEAP_LIMIT = "soft_heap_limit": i64;
    /// How often SQLite waits for writes to reach the disk.
    SYNCHRONOUS = "synchronous": Synchronous, OutsideTransaction;
    /// Where temporary tables and indexes are kept. Changing it drops the
    /// existing ones.
    TEMP_STORE = "temp_store": TempStore, OutsideTransaction;
    /// The most helper threads a statement may start.
    THREADS = "threads": u32;
    /// Whether schemas may use functions and virtual tables that are not
    /// marked safe.
    TRUSTED_SCHEMA = "trusted_schema": bool;
    /// A number stored in the database header for the application to use.
    USER_VERSION = "user_version": i32;
    /// The WAL size in pages that starts an automatic checkpoint; zero or less
    /// turns them off.
    WAL_AUTOCHECKPOINT = "wal_autocheckpoint": i32;
}

/// `PRAGMA user_version`-style reads that cannot be set.
macro_rules! read_only {
    ($($(#[$doc:meta])* $function:ident = $name:literal: $ty:ty;)+) => {$(
        $(#[$doc])*
        #[doc = ""]
        #[doc = concat!("[SQLite documentation](https://sqlite.org/pragma.html#pragma_", $name, ")")]
        #[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
        pub const fn $function() -> GetSetting<$ty> {
            GetSetting { name: $name, marker: PhantomData }
        }
    )+};
}

read_only! {
    /// A number that changes when another connection commits to the database.
    data_version = "data_version": i64;
    /// The number of unused pages in the file.
    freelist_count = "freelist_count": i64;
    /// The number of pages in the file.
    page_count = "page_count": i64;
    /// The number SQLite increases whenever the schema changes.
    schema_version = "schema_version": i64;
}

impl PragmaRow {
    /// Decodes the column at `index`, counting from zero.
    ///
    /// # Errors
    ///
    /// Returns an error when the row has no such column or its value does not
    /// fit `T`.
    pub fn get<T: FromSQLiteValue>(&self, index: usize) -> Result<T, DrizzleError> {
        let value = self.values().get(index).ok_or_else(|| {
            DrizzleError::ConversionError(format!("PRAGMA row has no column {index}").into())
        })?;
        T::from_sqlite_ref(super::value_ref(value))
    }
}
