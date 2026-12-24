use crate::dialect::Dialect;

/// A driver's value type: what bound parameters hold (`SQLiteValue`,
/// `PostgresValue`, `MySQLValue`, ...).
///
/// Every [`SQL`](crate::SQL) fragment is generic over one, and it fixes the
/// dialect: placeholder syntax, identifier quoting, and type mappings.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a SQL parameter type",
    label = "use a dialect-specific value type (e.g., SQLiteValue, PostgresValue)"
)]
pub trait SQLParam: Clone + core::fmt::Debug {
    /// The dialect, at runtime.
    const DIALECT: Dialect;

    /// The dialect, as a type ([`SQLiteDialect`](crate::SQLiteDialect),
    /// [`PostgresDialect`](crate::PostgresDialect) or
    /// [`MySQLDialect`](crate::MySQLDialect)).
    ///
    /// Selects type mappings ([`SQLTypeToRust`](crate::row::SQLTypeToRust),
    /// [`DialectTypes`](crate::dialect::DialectTypes)) and dialect-only
    /// features ([`DialectSupports`](crate::DialectSupports)).
    type DialectMarker: crate::dialect::DialectTypes;

    /// Converts a `LIMIT`/`OFFSET` value into a parameter, or returns `None`
    /// to write it as a literal (the default).
    ///
    /// Binding keeps the SQL text the same across pages, so a cached
    /// prepared statement can be reused.
    #[inline]
    #[must_use]
    fn pagination_param(value: usize) -> Option<Self> {
        let _ = value;
        None
    }

    /// Binds `value` as text, for a dialect whose `Uuid` columns may hold
    /// either text or bytes. `None` (the default) for any other.
    #[cfg(feature = "uuid")]
    #[doc(hidden)]
    #[must_use]
    fn uuid_text(value: &uuid::Uuid) -> Option<Self> {
        let _ = value;
        None
    }

    /// Appends this value to `buf` as a SQL literal of this dialect.
    ///
    /// Used where a statement cannot take bound parameters, such as the body
    /// of a `CREATE VIEW`. Returns `false`, having written nothing, when the
    /// value has no literal form; the default knows none.
    #[inline]
    fn write_literal(&self, buf: &mut crate::prelude::String) -> bool {
        let _ = buf;
        false
    }
}

/// A value type that can borrow its data, such as `SQLiteValue<'a>`.
///
/// Lets generic code lend a stored value for one query, or copy what it
/// borrows so it can be kept: [`SQL::into_owned`](crate::SQL::into_owned) and
/// [`PreparedStatement`](crate::prepared::PreparedStatement) use it. Each
/// dialect's value type implements it.
pub trait BorrowedParam: SQLParam {
    /// The same value type, borrowing for `'b`.
    type At<'b>: SQLParam;

    /// Lends this value without copying its text or bytes.
    fn lend(&self) -> Self::At<'_>;

    /// Copies the borrowed data, giving a value valid for any lifetime. Data
    /// the value already owns is moved.
    fn detach<'b>(self) -> Self::At<'b>;
}
