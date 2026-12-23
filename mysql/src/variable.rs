//! Session variables: `SET SESSION` and `SELECT @@SESSION`.
//!
//! Run a variable's statement with `db.variable(..)`, or `tx.variable(..)`
//! inside a transaction. Each returns the value now in effect, in the
//! variable's own type.
//!
//! ```ignore
//! use drizzle::mysql::variable::{self, SQLMode};
//! use std::time::Duration;
//!
//! db.variable(variable::MAX_EXECUTION_TIME.set(Duration::from_secs(5)))?;
//!
//! let modes = db.variable(variable::SQL_MODE.get())?;
//! db.variable(variable::SQL_MODE.set(modes.without(SQLMode::OnlyFullGroupBy)))?;
//! ```
//!
//! A variable belongs to the connection, and rolling back a transaction does
//! not restore it. A `mysql_async` handle over a pool runs each statement on
//! any free connection, so it has no `variable` method; change variables with
//! `tx.variable(..)` there. The pool resets a connection's variables when it
//! gets it back, unless you turned `reset_connection` off.
//!
//! `time_zone` is not listed because the drivers keep it at UTC to decode
//! `TIMESTAMP` columns.

use core::fmt;
use core::time::Duration;

use drizzle_core::error::DrizzleError;
use drizzle_core::{SQL, ToSQL};

use crate::prelude::*;
use crate::transaction::IsolationLevel;
use crate::values::MySQLValue;

/// A MySQL session variable with a value of type `T`.
///
/// The constants in this module list them.
pub struct Variable<T> {
    name: &'static str,
    encode: fn(T) -> MySQLValue<'static>,
    decode: fn(&str) -> Option<T>,
}

impl<T> Clone for Variable<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Variable<T> {}

impl<T> fmt::Debug for Variable<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Variable").field(&self.name).finish()
    }
}

impl<T> Variable<T> {
    /// The variable's name, such as `foreign_key_checks`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// Reads the variable.
    pub const fn get(self) -> VariableStatement<T> {
        VariableStatement {
            variable: self,
            change: None,
        }
    }

    /// Changes the variable for the rest of the connection.
    ///
    /// MySQL moves a number outside the variable's range to the nearest one
    /// allowed without an error; the returned value is what it chose.
    pub fn set(self, value: T) -> VariableStatement<T> {
        VariableStatement {
            variable: self,
            change: Some(Change::Set((self.encode)(value))),
        }
    }

    /// Returns the variable to the server's global value.
    pub const fn reset(self) -> VariableStatement<T> {
        VariableStatement {
            variable: self,
            change: Some(Change::Reset),
        }
    }
}

#[derive(Debug, Clone)]
enum Change {
    Set(MySQLValue<'static>),
    Reset,
}

/// Reads or changes a [`Variable`]; made by [`Variable::get`],
/// [`Variable::set`] and [`Variable::reset`].
#[derive(Debug)]
#[must_use = "a variable statement does nothing until it runs (`db.variable(..)`)"]
pub struct VariableStatement<T> {
    variable: Variable<T>,
    change: Option<Change>,
}

impl<T> VariableStatement<T> {
    /// The `SET SESSION` to run first, if this changes the variable.
    #[doc(hidden)]
    #[must_use]
    pub fn change_sql<'a>(&self) -> Option<SQL<'a, MySQLValue<'a>>> {
        let set = SQL::raw(format!("SET SESSION {} =", self.variable.name));
        self.change.as_ref().map(|change| match change {
            Change::Set(value) => set.append(SQL::param(value.clone())),
            // `= DEFAULT` turns `foreign_key_checks` and `unique_checks` off,
            // whatever the server's global value is.
            Change::Reset => set.append(SQL::raw(format!("@@GLOBAL.{}", self.variable.name))),
        })
    }

    /// Reads the variable. MySQL reports variables as numbers or text; the
    /// cast makes them all text for [`decode`](Self::decode).
    #[doc(hidden)]
    #[must_use]
    pub fn read_sql<'a>(&self) -> SQL<'a, MySQLValue<'a>> {
        SQL::raw(format!(
            "SELECT CAST(@@SESSION.{} AS CHAR)",
            self.variable.name
        ))
    }

    #[doc(hidden)]
    pub fn decode(&self, rows: &[String]) -> Result<T, DrizzleError> {
        let name = self.variable.name;
        let value = rows
            .first()
            .ok_or_else(|| DrizzleError::Other(format!("`{name}` returned no value").into()))?;
        (self.variable.decode)(value).ok_or_else(|| {
            DrizzleError::ConversionError(
                format!("`{value}` is not a valid value for `{name}`").into(),
            )
        })
    }
}

impl<'a, T> ToSQL<'a, MySQLValue<'a>> for VariableStatement<T> {
    fn to_sql(&self) -> SQL<'a, MySQLValue<'a>> {
        self.change_sql().unwrap_or_else(|| self.read_sql())
    }
}

macro_rules! modes {
    ($($(#[$doc:meta])* $mode:ident = $name:literal;)+) => {
        /// One flag of [`SQL_MODE`].
        ///
        /// Flags that change how SQL is parsed, such as `ANSI_QUOTES`, are left
        /// out: queries drizzle generates would break under some of them.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[non_exhaustive]
        pub enum SQLMode {
            $($(#[$doc])* $mode,)+
        }

        impl SQLMode {
            /// The flag's name in SQL, such as `STRICT_TRANS_TABLES`.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Self::$mode => $name,)+ }
            }
        }
    };
}

modes! {
    /// Accept dates such as `2024-02-31`.
    AllowInvalidDates = "ALLOW_INVALID_DATES";
    /// Dividing by zero is an error when writing in strict mode.
    ErrorForDivisionByZero = "ERROR_FOR_DIVISION_BY_ZERO";
    /// Writing `0` to an `AUTO_INCREMENT` column stores `0`.
    NoAutoValueOnZero = "NO_AUTO_VALUE_ON_ZERO";
    /// Asking for an unavailable storage engine is an error.
    NoEngineSubstitution = "NO_ENGINE_SUBSTITUTION";
    /// Reject the date `0000-00-00` in strict mode.
    NoZeroDate = "NO_ZERO_DATE";
    /// Reject dates with a zero month or day in strict mode.
    NoZeroInDate = "NO_ZERO_IN_DATE";
    /// Reject selected columns that are neither grouped nor aggregated.
    OnlyFullGroupBy = "ONLY_FULL_GROUP_BY";
    /// Return `CHAR` values padded with spaces to their full length.
    PadCharToFullLength = "PAD_CHAR_TO_FULL_LENGTH";
    /// Reject invalid values in every table.
    StrictAllTables = "STRICT_ALL_TABLES";
    /// Reject invalid values in transactional tables.
    StrictTransTables = "STRICT_TRANS_TABLES";
    /// Cut off extra fractional seconds instead of rounding them.
    TimeTruncateFractional = "TIME_TRUNCATE_FRACTIONAL";
}

/// The flags of [`SQL_MODE`].
///
/// Flags the server reports that [`SQLMode`] does not list are kept, so
/// reading the variable, changing one flag and setting it leaves the others
/// as they were.
///
/// # Examples
///
/// ```
/// use drizzle_mysql::variable::{SQLMode, SQLModes};
///
/// let modes = SQLModes::new()
///     .with(SQLMode::StrictTransTables)
///     .with(SQLMode::OnlyFullGroupBy)
///     .without(SQLMode::OnlyFullGroupBy);
/// assert!(modes.contains(SQLMode::StrictTransTables));
/// assert_eq!(modes.to_string(), "STRICT_TRANS_TABLES");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct SQLModes(Vec<Cow<'static, str>>);

impl SQLModes {
    /// No flags.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds `mode`.
    pub fn with(mut self, mode: SQLMode) -> Self {
        if !self.contains(mode) {
            self.0.push(Cow::Borrowed(mode.name()));
        }
        self
    }

    /// Removes `mode`.
    pub fn without(mut self, mode: SQLMode) -> Self {
        // MySQL reports these beside the flags they stand for, and setting one
        // again would bring `mode` back.
        self.0
            .retain(|name| name != mode.name() && name != "TRADITIONAL" && name != "ANSI");
        self
    }

    /// Whether `mode` is set.
    #[must_use]
    pub fn contains(&self, mode: SQLMode) -> bool {
        self.0.iter().any(|name| name == mode.name())
    }

    fn parse(value: &str) -> Self {
        Self(
            value
                .split(',')
                .filter(|name| !name.is_empty())
                .map(|name| Cow::Owned(name.into()))
                .collect(),
        )
    }
}

impl fmt::Display for SQLModes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join(","))
    }
}

const fn boolean(name: &'static str) -> Variable<bool> {
    Variable {
        name,
        encode: |value| MySQLValue::Int(value.into()),
        decode: |value| match value {
            "1" | "ON" => Some(true),
            "0" | "OFF" => Some(false),
            _ => None,
        },
    }
}

const fn number(name: &'static str) -> Variable<u64> {
    Variable {
        name,
        encode: MySQLValue::UInt,
        decode: |value| value.parse().ok(),
    }
}

/// A duration below one unit rounds up to one, because zero often means "no
/// limit".
const fn milliseconds(name: &'static str) -> Variable<Duration> {
    Variable {
        name,
        encode: |value| {
            let millis = value.as_nanos().div_ceil(1_000_000);
            MySQLValue::UInt(u64::try_from(millis).unwrap_or(u64::MAX))
        },
        decode: |value| value.parse().ok().map(Duration::from_millis),
    }
}

const fn seconds(name: &'static str) -> Variable<Duration> {
    Variable {
        name,
        encode: |value| {
            MySQLValue::UInt(
                value
                    .as_secs()
                    .saturating_add((value.subsec_nanos() > 0).into()),
            )
        },
        decode: |value| value.parse().ok().map(Duration::from_secs),
    }
}

/// The deepest a recursive common table expression may go.
pub const CTE_MAX_RECURSION_DEPTH: Variable<u64> = number("cte_max_recursion_depth");

/// Whether foreign keys are enforced. Turning it back on does not check rows
/// written while it was off.
pub const FOREIGN_KEY_CHECKS: Variable<bool> = boolean("foreign_key_checks");

/// The longest result `GROUP_CONCAT` returns, in bytes; longer ones are cut
/// off.
pub const GROUP_CONCAT_MAX_LEN: Variable<u64> = number("group_concat_max_len");

/// How long to wait for an InnoDB row lock before failing, in whole seconds.
pub const INNODB_LOCK_WAIT_TIMEOUT: Variable<Duration> = seconds("innodb_lock_wait_timeout");

/// The memory each join without an index may use, in bytes.
pub const JOIN_BUFFER_SIZE: Variable<u64> = number("join_buffer_size");

/// How long to wait for a metadata lock, such as `ALTER TABLE` takes, in whole
/// seconds.
pub const LOCK_WAIT_TIMEOUT: Variable<Duration> = seconds("lock_wait_timeout");

/// How long a read-only `SELECT` may run; zero is no limit.
pub const MAX_EXECUTION_TIME: Variable<Duration> = milliseconds("max_execution_time");

/// The most rows a `SELECT` may be expected to read before it is refused.
pub const MAX_JOIN_SIZE: Variable<u64> = number("max_join_size");

/// How long the server waits for the client to send more data, in whole
/// seconds.
pub const NET_READ_TIMEOUT: Variable<Duration> = seconds("net_read_timeout");

/// How long the server waits for the client to accept data, in whole seconds.
pub const NET_WRITE_TIMEOUT: Variable<Duration> = seconds("net_write_timeout");

/// The memory each sort may use, in bytes.
pub const SORT_BUFFER_SIZE: Variable<u64> = number("sort_buffer_size");

/// How strictly the server treats values and queries.
///
/// The drivers always remove `NO_UNSIGNED_SUBTRACTION` and `REAL_AS_FLOAT`,
/// which change the types of results.
pub const SQL_MODE: Variable<SQLModes> = Variable {
    name: "sql_mode",
    encode: |modes| MySQLValue::from(modes.0.join(",")),
    decode: |value| Some(SQLModes::parse(value)),
};

/// Whether to refuse `UPDATE` and `DELETE` statements that have neither a
/// `WHERE` on a key nor a `LIMIT`.
pub const SQL_SAFE_UPDATES: Variable<bool> = boolean("sql_safe_updates");

/// The largest in-memory temporary table, in bytes.
pub const TMP_TABLE_SIZE: Variable<u64> = number("tmp_table_size");

/// The isolation level of the transactions that follow.
pub const TRANSACTION_ISOLATION: Variable<IsolationLevel> = Variable {
    name: "transaction_isolation",
    encode: |level| {
        MySQLValue::from(match level {
            IsolationLevel::ReadUncommitted => "READ-UNCOMMITTED",
            IsolationLevel::ReadCommitted => "READ-COMMITTED",
            IsolationLevel::RepeatableRead => "REPEATABLE-READ",
            IsolationLevel::Serializable => "SERIALIZABLE",
        })
    },
    decode: |value| {
        Some(match value {
            "READ-UNCOMMITTED" => IsolationLevel::ReadUncommitted,
            "READ-COMMITTED" => IsolationLevel::ReadCommitted,
            "REPEATABLE-READ" => IsolationLevel::RepeatableRead,
            "SERIALIZABLE" => IsolationLevel::Serializable,
            _ => return None,
        })
    },
};

/// Whether the transactions that follow are read-only.
pub const TRANSACTION_READ_ONLY: Variable<bool> = boolean("transaction_read_only");

/// Whether secondary unique indexes are checked. With it off, InnoDB may let
/// duplicates in; turn it off only to load data known to be unique.
pub const UNIQUE_CHECKS: Variable<bool> = boolean("unique_checks");

/// How long the server keeps an idle connection open, in whole seconds.
pub const WAIT_TIMEOUT: Variable<Duration> = seconds("wait_timeout");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_bound() {
        let sql = FOREIGN_KEY_CHECKS.set(false).to_sql();
        assert_eq!(sql.sql(), "SET SESSION foreign_key_checks = ?");
        let sql = FOREIGN_KEY_CHECKS.reset().to_sql();
        assert_eq!(
            sql.sql(),
            "SET SESSION foreign_key_checks = @@GLOBAL.foreign_key_checks"
        );
        let sql = FOREIGN_KEY_CHECKS.get().to_sql();
        assert_eq!(
            sql.sql(),
            "SELECT CAST(@@SESSION.foreign_key_checks AS CHAR)"
        );
    }

    #[test]
    fn durations_round_up_to_the_variables_unit() {
        let short = Duration::from_micros(1500);
        assert_eq!((MAX_EXECUTION_TIME.encode)(short), MySQLValue::UInt(2));
        assert_eq!((WAIT_TIMEOUT.encode)(short), MySQLValue::UInt(1));
        assert_eq!((WAIT_TIMEOUT.encode)(Duration::ZERO), MySQLValue::UInt(0));
        assert_eq!(
            (WAIT_TIMEOUT.encode)(Duration::MAX),
            MySQLValue::UInt(u64::MAX)
        );
    }

    #[test]
    fn combined_modes_do_not_bring_a_removed_flag_back() {
        let modes = SQLModes::parse("STRICT_ALL_TABLES,ANSI_QUOTES,TRADITIONAL")
            .without(SQLMode::StrictAllTables);
        assert_eq!(modes.to_string(), "ANSI_QUOTES");
    }
}
