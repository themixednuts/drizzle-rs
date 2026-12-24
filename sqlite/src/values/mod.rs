//! `SQLite` values: [`SQLiteValue`] (bound parameters and decoded cells),
//! its borrowed view, and the insert and update field types used
//! by generated models.

mod conversions;
mod drivers;
#[cfg(any(feature = "chrono", feature = "time"))]
pub(crate) mod duration;
mod insert;
#[cfg(feature = "serde")]
mod json;
mod update;

pub use insert::*;
pub use update::*;

use crate::prelude::*;
use crate::traits::FromSQLiteValue;
use drizzle_core::{
    dialect::Dialect,
    error::DrizzleError,
    sql::SQL,
    traits::{BorrowedParam, SQLParam},
};

//------------------------------------------------------------------------------
// SQLiteValue Definition
//------------------------------------------------------------------------------

/// A value in one of `SQLite`'s five storage classes.
///
/// Used for bound parameters and for values read from a row. Text and blob
/// payloads may borrow for `'a`. To keep a value longer, turn it into a
/// `SQLiteValue<'static>` with [`into_owned`](Self::into_owned). Booleans are stored as `Integer(0)` / `Integer(1)`.
#[derive(Debug, Clone, PartialEq, PartialOrd, Default)]
pub enum SQLiteValue<'a> {
    /// Integer value (i64)
    Integer(i64),
    /// Real value (f64)
    Real(f64),
    /// Text value (borrowed or owned string)
    Text(Cow<'a, str>),
    /// Blob value (borrowed or owned binary data)
    Blob(Cow<'a, [u8]>),
    /// NULL value
    #[default]
    Null,
}

/// Borrowed view of a `SQLite` value.
///
/// This is the zero-copy read-side representation used by custom column
/// decoders. Text and blob payloads borrow directly from the driver row or
/// from an existing [`SQLiteValue`].
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub enum SQLiteValueRef<'a> {
    /// Integer value (i64)
    Integer(i64),
    /// Real value (f64)
    Real(f64),
    /// Text value
    Text(&'a str),
    /// Blob value
    Blob(&'a [u8]),
    /// NULL value
    #[default]
    Null,
}

impl<'a> SQLiteValueRef<'a> {
    /// Converts this borrowed value into a `SQLiteValue`.
    #[inline]
    #[must_use]
    pub const fn into_value(self) -> SQLiteValue<'a> {
        match self {
            Self::Integer(value) => SQLiteValue::Integer(value),
            Self::Real(value) => SQLiteValue::Real(value),
            Self::Text(value) => SQLiteValue::Text(Cow::Borrowed(value)),
            Self::Blob(value) => SQLiteValue::Blob(Cow::Borrowed(value)),
            Self::Null => SQLiteValue::Null,
        }
    }

    /// Converts a rusqlite borrowed value into a dialect-neutral borrowed
    /// value.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] if a `TEXT` value is not valid
    /// UTF-8.
    #[cfg(feature = "rusqlite")]
    #[inline]
    pub fn try_from_rusqlite_value_ref(
        value: ::rusqlite::types::ValueRef<'a>,
    ) -> Result<Self, DrizzleError> {
        match value {
            ::rusqlite::types::ValueRef::Null => Ok(Self::Null),
            ::rusqlite::types::ValueRef::Integer(value) => Ok(Self::Integer(value)),
            ::rusqlite::types::ValueRef::Real(value) => Ok(Self::Real(value)),
            ::rusqlite::types::ValueRef::Text(value) => {
                let value = core::str::from_utf8(value).map_err(|e| {
                    DrizzleError::ConversionError(format!("invalid UTF-8: {e}").into())
                })?;
                Ok(Self::Text(value))
            }
            ::rusqlite::types::ValueRef::Blob(value) => Ok(Self::Blob(value)),
        }
    }
}

impl<'a> From<SQLiteValueRef<'a>> for SQLiteValue<'a> {
    #[inline]
    fn from(value: SQLiteValueRef<'a>) -> Self {
        value.into_value()
    }
}

impl<'a> From<&'a SQLiteValue<'_>> for SQLiteValueRef<'a> {
    #[inline]
    fn from(value: &'a SQLiteValue<'_>) -> Self {
        value.as_ref()
    }
}

impl SQLiteValue<'_> {
    /// Returns true if this value is NULL.
    #[inline]
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, SQLiteValue::Null)
    }

    /// Returns the integer value if this is an INTEGER.
    #[inline]
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            SQLiteValue::Integer(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the real value if this is a REAL.
    #[inline]
    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match self {
            SQLiteValue::Real(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the text value if this is TEXT.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            SQLiteValue::Text(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    /// Returns the blob value if this is BLOB.
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            SQLiteValue::Blob(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    /// Returns a borrowed view of this value.
    #[inline]
    #[must_use]
    pub fn as_ref(&self) -> SQLiteValueRef<'_> {
        match self {
            SQLiteValue::Integer(value) => SQLiteValueRef::Integer(*value),
            SQLiteValue::Real(value) => SQLiteValueRef::Real(*value),
            SQLiteValue::Text(value) => SQLiteValueRef::Text(value.as_ref()),
            SQLiteValue::Blob(value) => SQLiteValueRef::Blob(value.as_ref()),
            SQLiteValue::Null => SQLiteValueRef::Null,
        }
    }

    /// Copies any borrowed text or bytes, so the value can outlive `'a`.
    #[inline]
    #[must_use]
    pub fn into_owned(self) -> SQLiteValue<'static> {
        match self {
            SQLiteValue::Integer(value) => SQLiteValue::Integer(value),
            SQLiteValue::Real(value) => SQLiteValue::Real(value),
            SQLiteValue::Text(value) => SQLiteValue::Text(Cow::Owned(value.into_owned())),
            SQLiteValue::Blob(value) => SQLiteValue::Blob(Cow::Owned(value.into_owned())),
            SQLiteValue::Null => SQLiteValue::Null,
        }
    }

    /// Decodes this value into `T` with [`FromSQLiteValue`].
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use drizzle_sqlite::values::SQLiteValue;
    /// let num: i64 = SQLiteValue::Integer(42).convert()?;
    /// assert_eq!(num, 42);
    /// # Ok::<(), drizzle_core::error::DrizzleError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the stored variant cannot
    /// be decoded into `T`.
    pub fn convert<T: FromSQLiteValue>(self) -> Result<T, DrizzleError> {
        T::from_sqlite_ref(self.as_ref())
    }

    /// Decodes this value into `T` without consuming it. See
    /// [`convert`](Self::convert).
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the stored variant cannot
    /// be decoded into `T`.
    pub fn convert_ref<T: FromSQLiteValue>(&self) -> Result<T, DrizzleError> {
        T::from_sqlite_ref(self.as_ref())
    }
}

impl core::fmt::Display for SQLiteValue<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let value = match self {
            SQLiteValue::Integer(i) => i.to_string(),
            SQLiteValue::Real(r) => r.to_string(),
            SQLiteValue::Text(cow) => cow.to_string(),
            SQLiteValue::Blob(cow) => String::from_utf8_lossy(cow).to_string(),
            SQLiteValue::Null => String::new(),
        };
        write!(f, "{value}")
    }
}

// Implement core traits required by Drizzle
impl SQLParam for SQLiteValue<'_> {
    const DIALECT: Dialect = Dialect::SQLite;
    type DialectMarker = drizzle_core::dialect::SQLiteDialect;

    #[cfg(feature = "uuid")]
    fn uuid_text(value: &uuid::Uuid) -> Option<Self> {
        Some(SQLiteValue::Text(value.to_string().into()))
    }

    fn write_literal(&self, buf: &mut String) -> bool {
        use core::fmt::Write;
        match self {
            SQLiteValue::Null => buf.push_str("NULL"),
            SQLiteValue::Integer(value) => {
                let _ = write!(buf, "{value}");
            }
            // `{:?}` keeps a decimal point or exponent, so SQLite reads a
            // REAL rather than an INTEGER. SQLite has no NaN literal, and
            // stores NaN as NULL anyway.
            SQLiteValue::Real(value) if value.is_nan() => return false,
            SQLiteValue::Real(value) if value.is_infinite() => {
                buf.push_str(if value.is_sign_positive() {
                    "9e999"
                } else {
                    "-9e999"
                });
            }
            SQLiteValue::Real(value) => {
                let _ = write!(buf, "{value:?}");
            }
            SQLiteValue::Text(text) if text.contains('\0') => return false,
            SQLiteValue::Text(text) => {
                buf.push('\'');
                buf.push_str(&text.replace('\'', "''"));
                buf.push('\'');
            }
            SQLiteValue::Blob(bytes) => {
                buf.push_str("X'");
                for byte in bytes.iter() {
                    let _ = write!(buf, "{byte:02X}");
                }
                buf.push('\'');
            }
        }
        true
    }
}

impl BorrowedParam for SQLiteValue<'_> {
    type At<'b> = SQLiteValue<'b>;

    fn lend(&self) -> SQLiteValue<'_> {
        self.as_ref().into_value()
    }

    fn detach<'b>(self) -> SQLiteValue<'b> {
        self.into_owned()
    }
}

impl<'a> From<SQLiteValue<'a>> for SQL<'a, SQLiteValue<'a>> {
    fn from(value: SQLiteValue<'a>) -> Self {
        SQL::param(value)
    }
}
