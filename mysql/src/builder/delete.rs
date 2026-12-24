//! `DELETE` builder states and clause methods. See [`DeleteBuilder`].

use crate::values::MySQLValue;

pub use drizzle_core::builder::{DeleteInitial, DeleteWhereSet};

/// Builder state after `order_by` on a `DELETE`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteOrderSet;

/// Builder state after `limit` on a `DELETE`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeleteLimitSet;

impl drizzle_core::ExecutableState for DeleteOrderSet {
    type Rows<R: drizzle_core::row::RowCount> = drizzle_core::row::ZeroOrMore;
}
impl drizzle_core::ExecutableState for DeleteLimitSet {
    type Rows<R: drizzle_core::row::RowCount> = drizzle_core::row::ZeroOrMore;
}

/// A `DELETE` query being built for `MySQL`.
///
/// This is [`QueryBuilder`](super::QueryBuilder) in one of the `Delete*`
/// states. Start it with [`QueryBuilder::delete`](super::QueryBuilder::delete).
///
/// # Clause order
///
/// 1. `where` (required): the rows to delete. `r#where(true)` deletes every
///    row.
/// 2. Optionally `order_by`, then optionally `limit`.
///
/// `prepare()` is available once `where` is set. The WHERE and ORDER BY may only
/// reference the target table; other tables do not compile. `MySQL` has no
/// `RETURNING`.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::{asc, expr::eq};
///
/// let query = db
///     .delete(users)
///     .r#where(eq(users.active, false))
///     .order_by(asc(users.id))
///     .limit(4);
/// assert_eq!(
///     query.to_sql().sql(),
///     "DELETE FROM `users` WHERE `users`.`active` = ? ORDER BY `users`.`id` ASC LIMIT ?"
/// );
/// ```
pub type DeleteBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (DeleteBuilder query ['a] 'a MySQLValue<'a>; ())
    ///
    /// ```compile_fail
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// // `posts` is not part of this statement.
    /// let query = db.delete(users).r#where(eq(posts.id, 1));
    /// ```
    delete_where;
}

mutation_builder_methods!(
    DeleteBuilder,
    order_by: [DeleteWhereSet] => DeleteOrderSet,
    limit: [DeleteWhereSet, DeleteOrderSet] => DeleteLimitSet,
);
