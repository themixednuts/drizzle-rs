//! Configuration settings: `SET`, `SET LOCAL`, `SHOW`, and custom settings
//! for row-level security.
//!
//! Run a setting's statement with `db.setting(..)`, or `tx.setting(..)` inside
//! a transaction. Each returns the value now in effect, in the setting's own
//! type.
//!
//! ```ignore
//! use drizzle::postgres::setting::{self, SearchPath, Setting, Custom};
//! use std::time::Duration;
//!
//! db.setting(setting::STATEMENT_TIMEOUT.set(Duration::from_secs(30)))?;
//! let path: SearchPath = db.setting(setting::SEARCH_PATH.get())?;
//!
//! // A custom setting, read by row-level security policies with
//! // `current_setting('app.tenant_id')`.
//! const TENANT_ID: Setting<i64, Custom> = setting::custom("app.tenant_id");
//!
//! db.transaction(TransactionConfig::new(), |tx| {
//!     tx.setting(TENANT_ID.set_local(42))?;
//!     tx.select(()).from(documents).all()
//! })?;
//! ```
//!
//! [`set`](Setting::set) lasts as long as the connection. Behind a
//! transaction-mode pooler, such as PgBouncer, the next transaction may run on
//! another server connection, and another client may get this one with the
//! setting still changed. Use [`set_local`](Setting::set_local) there: it ends
//! with the transaction.
//!
//! Values are sent as bound parameters.

use core::fmt;
use core::marker::PhantomData;
use core::time::Duration;

use drizzle_core::error::DrizzleError;
use drizzle_core::{SQL, ToSQL, Token};

use crate::prelude::*;
use crate::transaction::IsolationLevel;
use crate::values::PostgresValue;

mod private {
    pub trait Sealed {}
}
use private::Sealed;

/// A statement the drivers run with `tx.setting(..)`, with the type it
/// returns. Made by the methods of [`Setting`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a setting statement",
    note = "call `.get()`, `.set(value)`, `.set_local(value)` or `.reset()` on a setting, as in `setting::STATEMENT_TIMEOUT.get()`"
)]
pub trait SettingStatement: Sealed {
    /// What running the statement returns.
    type Output;

    #[doc(hidden)]
    fn statement<'a>(&self) -> SQL<'a, PostgresValue<'a>>;

    #[doc(hidden)]
    fn decode(&self, value: Option<&str>) -> Result<Self::Output, DrizzleError>;
}

/// A [`SettingStatement`] that also works outside a transaction, with
/// `db.setting(..)`.
///
/// [`SetLocalSetting`] does not implement it: outside a transaction `SET LOCAL` has
/// no effect.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no effect outside a transaction",
    note = "run it with `tx.setting(..)` inside `db.transaction(..)`, or use `.set(value)` to change the setting for the whole connection"
)]
pub trait SessionStatement: SettingStatement {}

/// A [`SettingStatement`] that leaves nothing behind when the transaction
/// ends.
///
/// The Aurora Data API accepts only these: it runs each transaction on
/// whichever connection is free, so a session-wide change would reach other
/// callers.
#[diagnostic::on_unimplemented(
    message = "`{Self}` would outlive the transaction",
    note = "this driver shares its connections between callers; use `.set_local(value)`"
)]
pub trait LocalStatement: SettingStatement {}

/// Whether PostgreSQL defines a [`Setting`]: [`BuiltIn`] or [`Custom`].
pub trait SettingKind: Sealed {
    /// What reading a setting of type `T` returns.
    type Output<T>;

    #[doc(hidden)]
    fn decode<T: SettingValue>(
        name: &str,
        value: Option<&str>,
    ) -> Result<Self::Output<T>, DrizzleError>;
}

/// Marks a setting PostgreSQL defines, which always has a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltIn {}

/// Marks a setting the application defines; see [`custom`]. It reads as
/// `None` until it is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Custom {}

impl Sealed for BuiltIn {}

impl SettingKind for BuiltIn {
    type Output<T> = T;

    fn decode<T: SettingValue>(name: &str, value: Option<&str>) -> Result<T, DrizzleError> {
        let value = value
            .ok_or_else(|| DrizzleError::Other(format!("setting `{name}` has no value").into()))?;
        T::decode(value)
    }
}

impl Sealed for Custom {}

impl SettingKind for Custom {
    type Output<T> = Option<T>;

    // Once a transaction that set it locally ends, PostgreSQL keeps the
    // setting with an empty value rather than removing it.
    fn decode<T: SettingValue>(
        _name: &str,
        value: Option<&str>,
    ) -> Result<Option<T>, DrizzleError> {
        value
            .filter(|value| !value.is_empty())
            .map(T::decode)
            .transpose()
    }
}

/// A PostgreSQL setting with a value of type `T`.
///
/// The constants in this module list the common ones; [`custom`] names your
/// own.
pub struct Setting<T, Kind = BuiltIn> {
    name: &'static str,
    marker: PhantomData<fn() -> (T, Kind)>,
}

impl<T, Kind> Clone for Setting<T, Kind> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, Kind> Copy for Setting<T, Kind> {}

impl<T, Kind> fmt::Debug for Setting<T, Kind> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Setting").field(&self.name).finish()
    }
}

impl<T, Kind> Setting<T, Kind> {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            marker: PhantomData,
        }
    }

    /// The setting's name, such as `statement_timeout`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.name
    }
}

impl<T: SettingValue, Kind: SettingKind> Setting<T, Kind> {
    /// Reads the setting, like `SHOW`.
    #[must_use = "a setting statement does nothing until it runs (`db.setting(..)`)"]
    pub const fn get(self) -> GetSetting<T, Kind> {
        GetSetting(self)
    }

    /// Changes the setting for the rest of the connection, like `SET`. Inside
    /// a transaction, rolling back undoes it.
    #[must_use = "a setting statement does nothing until it runs (`db.setting(..)`)"]
    pub fn set(self, value: T) -> SetSetting<T, Kind> {
        SetSetting {
            setting: self,
            value: value.encode(),
        }
    }

    /// Changes the setting until the end of the transaction, like `SET LOCAL`.
    /// It runs only with `tx.setting(..)`.
    #[must_use = "a setting statement does nothing until it runs (`tx.setting(..)`)"]
    pub fn set_local(self, value: T) -> SetLocalSetting<T, Kind> {
        SetLocalSetting {
            setting: self,
            value: value.encode(),
        }
    }

    /// Returns the setting to its default, like `RESET`.
    #[must_use = "a setting statement does nothing until it runs (`db.setting(..)`)"]
    pub const fn reset(self) -> ResetSetting<T, Kind> {
        ResetSetting(self)
    }
}

/// Names a setting of your own, such as `app.tenant_id`, for policies and
/// triggers to read with `current_setting('app.tenant_id')`.
///
/// It reads as `None` when it is unset or empty. In a policy, write
/// `nullif(current_setting('app.tenant_id', true), '')::bigint` to match: the
/// setting is empty, not missing, once a transaction that set it locally has
/// ended on the same connection.
///
/// # Panics
///
/// Panics unless `name` is two or more identifiers separated by dots, as
/// PostgreSQL requires. In a `const` that is a compile error:
///
/// ```compile_fail
/// use drizzle_postgres::setting::{self, Custom, Setting};
///
/// const TENANT: Setting<i64, Custom> = setting::custom("tenant");
/// println!("{TENANT:?}");
/// ```
///
/// # Examples
///
/// ```
/// use drizzle_postgres::setting::{self, Custom, Setting};
///
/// const TENANT: Setting<i64, Custom> = setting::custom("app.tenant_id");
/// assert_eq!(TENANT.name(), "app.tenant_id");
/// ```
#[must_use]
pub const fn custom<T: SettingValue>(name: &'static str) -> Setting<T, Custom> {
    let bytes = name.as_bytes();
    let (mut index, mut dots, mut starts_part) = (0, 0, true);
    while index < bytes.len() {
        match bytes[index] {
            b'.' if !starts_part => {
                dots += 1;
                starts_part = true;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => starts_part = false,
            b'0'..=b'9' | b'$' if !starts_part => {}
            _ => panic!("a custom setting is named by identifiers separated by dots"),
        }
        index += 1;
    }
    assert!(
        dots > 0 && !starts_part,
        "a custom setting is named by identifiers separated by dots"
    );
    Setting::new(name)
}

/// Reads a setting; made by [`Setting::get`].
#[derive(Debug)]
pub struct GetSetting<T, Kind = BuiltIn>(Setting<T, Kind>);

/// Changes a setting for the connection; made by [`Setting::set`].
#[derive(Debug)]
pub struct SetSetting<T, Kind = BuiltIn> {
    setting: Setting<T, Kind>,
    value: String,
}

/// Changes a setting for the transaction; made by [`Setting::set_local`].
#[derive(Debug)]
pub struct SetLocalSetting<T, Kind = BuiltIn> {
    setting: Setting<T, Kind>,
    value: String,
}

/// Restores a setting's default; made by [`Setting::reset`].
#[derive(Debug)]
pub struct ResetSetting<T, Kind = BuiltIn>(Setting<T, Kind>);

fn text<'a>(value: impl Into<Cow<'a, str>>) -> SQL<'a, PostgresValue<'a>> {
    SQL::param(PostgresValue::Text(value.into()))
}

fn select<'a>(
    function: &'static str,
    args: impl IntoIterator<Item = SQL<'a, PostgresValue<'a>>>,
) -> SQL<'a, PostgresValue<'a>> {
    SQL::raw("SELECT").append(SQL::func(function, SQL::join(args, Token::COMMA)))
}

fn set_config<'a>(
    name: &'static str,
    value: SQL<'a, PostgresValue<'a>>,
    local: bool,
) -> SQL<'a, PostgresValue<'a>> {
    let local = SQL::raw(if local { "true" } else { "false" });
    select("set_config", [text(name), value, local])
}

macro_rules! statements {
    ($($statement:ident: $($marker:ident)+, |$this:ident| $name:expr, $sql:expr;)+) => {$(
        impl<T, Kind> Sealed for $statement<T, Kind> {}

        impl<T: SettingValue, Kind: SettingKind> SettingStatement for $statement<T, Kind> {
            type Output = Kind::Output<T>;

            fn statement<'a>(&self) -> SQL<'a, PostgresValue<'a>> {
                let $this = self;
                $sql
            }

            fn decode(&self, value: Option<&str>) -> Result<Self::Output, DrizzleError> {
                let $this = self;
                Kind::decode::<T>($name, value)
            }
        }

        $(impl<T: SettingValue, Kind: SettingKind> $marker for $statement<T, Kind> {})+

        impl<'a, T: SettingValue, Kind: SettingKind> ToSQL<'a, PostgresValue<'a>>
            for $statement<T, Kind>
        {
            fn to_sql(&self) -> SQL<'a, PostgresValue<'a>> {
                self.statement()
            }
        }
    )+};
}

statements! {
    // The second argument makes an unknown setting read as NULL.
    GetSetting: SessionStatement LocalStatement, |this| this.0.name,
        select("current_setting", [text(this.0.name), SQL::raw("true")]);
    SetSetting: SessionStatement, |this| this.setting.name,
        set_config(this.setting.name, text(this.value.clone()), false);
    SetLocalSetting: LocalStatement, |this| this.setting.name,
        set_config(this.setting.name, text(this.value.clone()), true);
    // PostgreSQL restores the default for NULL.
    ResetSetting: SessionStatement, |this| this.0.name,
        set_config(this.0.name, SQL::raw("NULL"), false);
}

/// The one column every setting statement returns.
#[doc(hidden)]
pub struct SettingRow(pub Option<String>);

#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
impl TryFrom<&crate::Row> for SettingRow {
    type Error = DrizzleError;

    fn try_from(row: &crate::Row) -> Result<Self, DrizzleError> {
        crate::traits::DrizzleRowByIndex::get_column(row, 0).map(Self)
    }
}

#[cfg(feature = "aws-data-api")]
impl TryFrom<&crate::aws_data_api::Row> for SettingRow {
    type Error = DrizzleError;

    fn try_from(row: &crate::aws_data_api::Row) -> Result<Self, DrizzleError> {
        row.try_get(0).map(Self)
    }
}

/// A Rust type that a [`Setting`] reads and writes as text.
///
/// Implement it to give a [`custom`] setting a type of your own.
pub trait SettingValue: Sized {
    /// Renders the value as it is stored in the setting.
    fn encode(&self) -> String;

    /// Reads the value back from [`encode`](Self::encode)'s text, or from the
    /// form PostgreSQL normalizes it to.
    ///
    /// # Errors
    ///
    /// Returns an error when `value` is not a value of this type.
    fn decode(value: &str) -> Result<Self, DrizzleError>;
}

fn invalid(kind: &str, value: &str) -> DrizzleError {
    DrizzleError::ConversionError(format!("`{value}` is not a valid {kind}").into())
}

impl SettingValue for String {
    fn encode(&self) -> String {
        self.clone()
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        Ok(value.into())
    }
}

impl SettingValue for bool {
    fn encode(&self) -> String {
        (if *self { "on" } else { "off" }).into()
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        match value {
            "on" | "true" | "yes" | "1" => Ok(true),
            "off" | "false" | "no" | "0" => Ok(false),
            _ => Err(invalid("boolean setting", value)),
        }
    }
}

macro_rules! parsed_values {
    ($($ty:ty),+) => {$(
        impl SettingValue for $ty {
            fn encode(&self) -> String {
                self.to_string()
            }

            fn decode(value: &str) -> Result<Self, DrizzleError> {
                value.parse().map_err(|_| invalid(stringify!($ty), value))
            }
        }
    )+};
}

parsed_values!(i32, u32, i64, f64);

#[cfg(feature = "uuid")]
impl SettingValue for uuid::Uuid {
    fn encode(&self) -> String {
        self.to_string()
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        value.parse().map_err(|_| invalid("UUID", value))
    }
}

/// Splits `90s` into the number and its unit.
fn quantity(value: &str) -> Option<(u64, &str)> {
    let digits = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(digits);
    Some((number.parse().ok()?, unit.trim_start()))
}

/// Milliseconds. A duration under one millisecond rounds up to one, because
/// PostgreSQL reads a zero timeout as "no timeout".
impl SettingValue for Duration {
    fn encode(&self) -> String {
        format!("{}ms", self.as_nanos().div_ceil(1_000_000))
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        let seconds = |number: u64, unit: u64| number.checked_mul(unit).map(Self::from_secs);
        quantity(value)
            .and_then(|(number, unit)| match unit {
                "us" => Some(Self::from_micros(number)),
                "ms" => Some(Self::from_millis(number)),
                "s" => Some(Self::from_secs(number)),
                "min" => seconds(number, 60),
                "h" => seconds(number, 60 * 60),
                "d" => seconds(number, 24 * 60 * 60),
                // PostgreSQL leaves the unit off zero only.
                "" if number == 0 => Some(Self::ZERO),
                _ => None,
            })
            .ok_or_else(|| invalid("duration", value))
    }
}

/// An amount of memory, for settings such as [`WORK_MEM`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteSize(u64);

impl ByteSize {
    /// A number of bytes. PostgreSQL rounds it to the setting's own unit,
    /// usually 1 or 8 kibibytes.
    #[must_use]
    pub const fn bytes(bytes: u64) -> Self {
        Self(bytes)
    }

    /// A number of kibibytes (1024 bytes).
    #[must_use]
    pub const fn kib(size: u32) -> Self {
        Self(size as u64 * 1024)
    }

    /// A number of mebibytes (1024 kibibytes).
    #[must_use]
    pub const fn mib(size: u32) -> Self {
        Self(size as u64 * 1024 * 1024)
    }

    /// A number of gibibytes (1024 mebibytes).
    #[must_use]
    pub const fn gib(size: u32) -> Self {
        Self(size as u64 * 1024 * 1024 * 1024)
    }

    /// The size in bytes.
    #[must_use]
    pub const fn as_bytes(self) -> u64 {
        self.0
    }
}

impl SettingValue for ByteSize {
    fn encode(&self) -> String {
        format!("{}B", self.0)
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        quantity(value)
            .and_then(|(number, unit)| {
                let unit: u64 = match unit {
                    "B" => 1,
                    "kB" => 1 << 10,
                    "MB" => 1 << 20,
                    "GB" => 1 << 30,
                    "TB" => 1 << 40,
                    "" if number == 0 => 1,
                    _ => return None,
                };
                number.checked_mul(unit).map(Self)
            })
            .ok_or_else(|| invalid("memory size", value))
    }
}

/// The schemas PostgreSQL searches for unqualified names, in order.
///
/// The names are quoted, so they are matched exactly as written. `$user`
/// stands for the schema named after the current user.
///
/// # Examples
///
/// ```
/// use drizzle_postgres::setting::SearchPath;
///
/// let path = SearchPath::new(["tenant_7", "public"]);
/// assert_eq!(path.schemas(), ["tenant_7", "public"]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchPath(Vec<String>);

impl SearchPath {
    /// A path of `schemas`, searched in order.
    pub fn new(schemas: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self(schemas.into_iter().map(Into::into).collect())
    }

    /// The schemas, in the order they are searched.
    #[must_use]
    pub fn schemas(&self) -> &[String] {
        &self.0
    }
}

impl SettingValue for SearchPath {
    fn encode(&self) -> String {
        self.0
            .iter()
            .map(|schema| format!("\"{}\"", schema.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn decode(value: &str) -> Result<Self, DrizzleError> {
        let error = || invalid("search path", value);
        let mut schemas = Vec::new();
        let mut rest = value.trim();
        while !rest.is_empty() {
            let after;
            if let Some(quoted) = rest.strip_prefix('"') {
                let mut schema = String::new();
                let mut quoted = quoted;
                loop {
                    let (part, tail) = quoted.split_once('"').ok_or_else(error)?;
                    schema.push_str(part);
                    match tail.strip_prefix('"') {
                        Some(tail) => {
                            schema.push('"');
                            quoted = tail;
                        }
                        None => {
                            after = tail.trim_start();
                            break;
                        }
                    }
                }
                schemas.push(schema);
            } else {
                let end = rest.find(',').unwrap_or(rest.len());
                let (schema, tail) = rest.split_at(end);
                schemas.push(schema.trim_end().into());
                after = tail;
            }
            rest = match after.strip_prefix(',') {
                Some(next) if !next.trim_start().is_empty() => next.trim_start(),
                None if after.is_empty() => after,
                _ => return Err(error()),
            };
        }
        Ok(Self(schemas))
    }
}

macro_rules! named_values {
    ($($(#[$doc:meta])* $ty:ident {
        $($(#[$variant_doc:meta])* $variant:ident = $name:literal,)+
    })+) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $ty {
            $($(#[$variant_doc])* $variant,)+
        }

        named_values!(@value $ty { $($variant = $name,)+ });
    )+};
    (@value $ty:ident { $($variant:ident = $name:literal,)+ }) => {
        impl SettingValue for $ty {
            fn encode(&self) -> String {
                match self { $(Self::$variant => $name.into(),)+ }
            }

            fn decode(value: &str) -> Result<Self, DrizzleError> {
                match value {
                    $($name => Ok(Self::$variant),)+
                    _ => Err(invalid(stringify!($ty), value)),
                }
            }
        }
    };
}

named_values! { @value IsolationLevel {
    ReadUncommitted = "read uncommitted",
    ReadCommitted = "read committed",
    RepeatableRead = "repeatable read",
    Serializable = "serializable",
}}

named_values! {
    /// When a commit reports success, for [`SYNCHRONOUS_COMMIT`].
    SynchronousCommit {
        /// Without waiting for the disk. A crash can lose recent commits but
        /// not corrupt the database.
        Off = "off",
        /// Once the local disk has it.
        Local = "local",
        /// Once the synchronous standbys have received it.
        RemoteWrite = "remote_write",
        /// Once the synchronous standbys have it on disk.
        On = "on",
        /// Once the synchronous standbys have applied it.
        RemoteApply = "remote_apply",
    }

    /// The least severe message sent to the client, for
    /// [`CLIENT_MIN_MESSAGES`].
    MessageLevel {
        /// The most detailed debugging output.
        Debug5 = "debug5",
        /// Detailed debugging output.
        Debug4 = "debug4",
        /// Debugging output.
        Debug3 = "debug3",
        /// Brief debugging output.
        Debug2 = "debug2",
        /// The least debugging output.
        Debug1 = "debug1",
        /// Messages for the server's administrator.
        Log = "log",
        /// Notices, such as a skipped `IF NOT EXISTS`.
        Notice = "notice",
        /// Warnings.
        Warning = "warning",
        /// Errors only.
        Error = "error",
    }

    /// Which triggers and rules fire, for [`SESSION_REPLICATION_ROLE`].
    ReplicationRole {
        /// The ordinary ones.
        Origin = "origin",
        /// Only those enabled for replicas. Foreign keys are not checked.
        Replica = "replica",
        /// The ordinary ones; replication tools use it to mark local changes.
        Local = "local",
    }

    /// How prepared statements are planned, for [`PLAN_CACHE_MODE`].
    PlanCacheMode {
        /// PostgreSQL chooses.
        Auto = "auto",
        /// One plan, reused for every set of parameters.
        ForceGenericPlan = "force_generic_plan",
        /// A new plan for each set of parameters.
        ForceCustomPlan = "force_custom_plan",
    }
}

macro_rules! settings {
    ($($(#[$doc:meta])* $constant:ident = $name:literal: $ty:ty;)+) => {
        $(
            $(#[$doc])*
            #[doc = ""]
            #[doc = concat!("The `", $name, "` setting.")]
            pub const $constant: Setting<$ty> = Setting::new($name);
        )+
    };
}

settings! {
    /// The name shown for the connection in `pg_stat_activity` and the logs.
    APPLICATION_NAME = "application_name": String;
    /// The least severe message the server sends.
    CLIENT_MIN_MESSAGES = "client_min_messages": MessageLevel;
    /// Whether new transactions are `DEFERRABLE`.
    DEFAULT_TRANSACTION_DEFERRABLE = "default_transaction_deferrable": bool;
    /// The isolation level of new transactions.
    DEFAULT_TRANSACTION_ISOLATION = "default_transaction_isolation": IsolationLevel;
    /// Whether new transactions are read-only.
    DEFAULT_TRANSACTION_READ_ONLY = "default_transaction_read_only": bool;
    /// How much memory the planner assumes is available for caching.
    EFFECTIVE_CACHE_SIZE = "effective_cache_size": ByteSize;
    /// Whether the planner may choose sequential scans when it has an
    /// alternative.
    ENABLE_SEQSCAN = "enable_seqscan": bool;
    /// How long a transaction may sit idle before the server closes the
    /// connection; zero is no limit.
    IDLE_IN_TRANSACTION_SESSION_TIMEOUT = "idle_in_transaction_session_timeout": Duration;
    /// How long a connection may sit idle outside a transaction before the
    /// server closes it; zero is no limit. PostgreSQL 14 and later.
    IDLE_SESSION_TIMEOUT = "idle_session_timeout": Duration;
    /// Whether expensive queries are compiled.
    JIT = "jit": bool;
    /// How long to wait for a lock before failing; zero waits forever.
    LOCK_TIMEOUT = "lock_timeout": Duration;
    /// The memory `VACUUM` and `CREATE INDEX` may use.
    MAINTENANCE_WORK_MEM = "maintenance_work_mem": ByteSize;
    /// The most parallel workers one plan node may start.
    MAX_PARALLEL_WORKERS_PER_GATHER = "max_parallel_workers_per_gather": u32;
    /// How prepared statements are planned.
    PLAN_CACHE_MODE = "plan_cache_mode": PlanCacheMode;
    /// The planner's cost of reading a page out of order.
    RANDOM_PAGE_COST = "random_page_cost": f64;
    /// The role whose permissions and policies apply, like `SET ROLE`; `none`
    /// is the role that connected.
    ROLE = "role": String;
    /// Whether row-level security filters rows. When it is off, a query that
    /// a policy would filter fails instead.
    ROW_SECURITY = "row_security": bool;
    /// The schemas searched for unqualified names.
    SEARCH_PATH = "search_path": SearchPath;
    /// Which triggers fire. Only a superuser may change it.
    SESSION_REPLICATION_ROLE = "session_replication_role": ReplicationRole;
    /// How long a statement may run; zero is no limit.
    STATEMENT_TIMEOUT = "statement_timeout": Duration;
    /// When a commit reports success.
    SYNCHRONOUS_COMMIT = "synchronous_commit": SynchronousCommit;
    /// The memory a connection may use for temporary tables. It is fixed once
    /// the connection has used one.
    TEMP_BUFFERS = "temp_buffers": ByteSize;
    /// The time zone for casts and functions without one, such as
    /// `Europe/Paris`.
    TIME_ZONE = "TimeZone": String;
    /// How long a transaction may take; zero is no limit. PostgreSQL 17 and
    /// later.
    TRANSACTION_TIMEOUT = "transaction_timeout": Duration;
    /// The memory each sort or hash may use before spilling to disk.
    WORK_MEM = "work_mem": ByteSize;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_bound() {
        let sql = APPLICATION_NAME
            .set("x'); DROP TABLE t; --".into())
            .to_sql();
        assert_eq!(sql.sql(), "SELECT set_config ($1, $2, false)");
        let sql = STATEMENT_TIMEOUT.set_local(Duration::from_secs(1)).to_sql();
        assert_eq!(sql.sql(), "SELECT set_config ($1, $2, true)");
    }

    #[test]
    fn durations_round_up_and_read_every_unit() {
        assert_eq!(Duration::from_nanos(1).encode(), "1ms");
        assert_eq!(Duration::ZERO.encode(), "0ms");
        for (text, seconds) in [("90s", 90), ("2min", 120), ("3h", 10800), ("1d", 86400)] {
            assert_eq!(
                Duration::decode(text).unwrap(),
                Duration::from_secs(seconds)
            );
        }
        assert_eq!(Duration::decode("0").unwrap(), Duration::ZERO);
        for text in ["", "-1", "5", "5 parsecs", "99999999999999999999s"] {
            assert!(Duration::decode(text).is_err(), "{text}");
        }
    }

    #[test]
    fn search_paths_round_trip() {
        for schemas in [
            vec![],
            vec!["public"],
            vec!["$user", "My \"App\", v2", "", "a b"],
        ] {
            let path = SearchPath::new(schemas);
            assert_eq!(SearchPath::decode(&path.encode()).unwrap(), path);
        }
        assert_eq!(
            SearchPath::decode("\"$user\", public,app").unwrap(),
            SearchPath::new(["$user", "public", "app"])
        );
        for text in ["\"open", "a,", "\"a\" b"] {
            assert!(SearchPath::decode(text).is_err(), "{text}");
        }
    }

    #[test]
    fn custom_names_are_checked() {
        for name in ["app.tenant", "_a.b$1.c"] {
            assert_eq!(custom::<String>(name).name(), name);
        }
        for name in ["app", "app.", ".app", "a..b", "a b.c", "1a.b", "a.b'"] {
            assert!(
                std::panic::catch_unwind(|| custom::<String>(name)).is_err(),
                "{name}"
            );
        }
    }
}
