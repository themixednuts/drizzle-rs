use drizzle_core::SQLColumn;

use crate::values::MySQLValue;

/// A generated column belonging to a MySQL table.
pub trait MySQLColumn<'a>: SQLColumn<'a, MySQLValue<'a>> {
    /// Whether the column uses MySQL's `AUTO_INCREMENT` behavior.
    const AUTO_INCREMENT: bool = false;

    /// The character set of a text column, if it or its table declares one.
    const CHARSET: Option<&'static str> = None;

    /// The collation of a text column, if it or its table declares one.
    const COLLATE: Option<&'static str> = None;
}

/// Marker for a column that MySQL can index directly.
///
/// `TEXT` and `BLOB` families require a prefix length, while `JSON` requires an
/// indexed generated scalar column. Those capabilities are intentionally kept
/// out of this marker.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used directly in a MySQL index",
    note = "use a bounded character/binary column, or index a generated scalar column for JSON"
)]
pub trait MySQLIndexColumn {}

impl<'a, T> MySQLColumn<'a> for &T
where
    T: MySQLColumn<'a>,
    for<'r> &'r T: SQLColumn<'a, MySQLValue<'a>>,
{
    const AUTO_INCREMENT: bool = T::AUTO_INCREMENT;
    const CHARSET: Option<&'static str> = T::CHARSET;
    const COLLATE: Option<&'static str> = T::COLLATE;
}

/// Rejects a column default that is not a variant of the column's enum.
#[doc(hidden)]
pub const fn check_enum_default<T: super::MySQLEnum>(variant: &str) {
    let mut index = 0;
    while index < T::VARIANTS.len() {
        if drizzle_core::str_eq(T::VARIANTS[index], variant) {
            return;
        }
        index += 1;
    }
    panic!("the column default is not a variant of its enum type")
}

/// Whether two columns can have one character set or collation, as far as they
/// declare it. A column that declares none has the database's.
#[doc(hidden)]
#[must_use]
pub const fn same_if_declared(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        _ => true,
    }
}
