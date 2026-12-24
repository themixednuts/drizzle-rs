//! `UPDATE` builder states and clause methods. See [`UpdateBuilder`].

use crate::common::MySQLSchemaType;
use crate::values::MySQLValue;

pub use drizzle_core::builder::{UpdateInitial, UpdateSetClauseSet, UpdateWhereSet};

/// Builder state after `order_by` on an `UPDATE`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateOrderSet;

/// Builder state after `limit` on an `UPDATE`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateLimitSet;

impl drizzle_core::ExecutableState for UpdateOrderSet {
    type Rows<R: drizzle_core::row::RowCount> = drizzle_core::row::ZeroOrMore;
}
impl drizzle_core::ExecutableState for UpdateLimitSet {
    type Rows<R: drizzle_core::row::RowCount> = drizzle_core::row::ZeroOrMore;
}

/// An `UPDATE` query being built for `MySQL`.
///
/// This is [`QueryBuilder`](super::QueryBuilder) in one of the `Update*`
/// states. Start it with [`QueryBuilder::update`](super::QueryBuilder::update).
///
/// # Clause order
///
/// 1. [`set`](Self::set) (required).
/// 2. `where` (required): the rows to update. `r#where(true)` updates every
///    row.
/// 3. Optionally `order_by`, then optionally `limit`.
///
/// `prepare()` is available once `where` is set. The WHERE and ORDER BY may
/// only reference the updated table; other tables do not compile. `MySQL`
/// has no `RETURNING`.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .update(users)
///     .set(UpdateUsers::default().with_name("Bob"))
///     .r#where(eq(users.active, true))
///     .order_by(desc(users.id))
///     .limit(1);
/// assert_eq!(
///     query.to_sql().sql(),
///     "UPDATE `users` SET `name` = ? WHERE `users`.`active` = ? ORDER BY `users`.`id` DESC LIMIT ?"
/// );
/// ```
pub type UpdateBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (UpdateBuilder query ['a] 'a MySQLValue<'a>; MySQLSchemaType)
    update_set;
    update_where;
}

mutation_builder_methods!(
    UpdateBuilder,
    order_by: [UpdateWhereSet] => UpdateOrderSet,
    limit: [UpdateWhereSet, UpdateOrderSet] => UpdateLimitSet,
);
