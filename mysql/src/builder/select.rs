//! `SELECT` builder states and clause methods.
//!
//! [`SelectBuilder`] is the builder returned by `QueryBuilder::select`. Its
//! state parameter only allows clauses in SQL order: `FROM`, joins, `WHERE`,
//! `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, `OFFSET`, then a row lock.

use super::QueryBuilder;
use crate::common::MySQLSchemaType;
use crate::index_hint::{ForceIndex, IgnoreIndex, IndexHintList, UseIndex, index_hint};
use crate::traits::MySQLTable;
use crate::values::MySQLValue;
use core::marker::PhantomData;
use drizzle_core::builder::{ExecutableState, OffsetAllowed, OrderAllowed};
use drizzle_core::order::ByRows;
use drizzle_core::row::RowCount;
use drizzle_core::{ClauseAllowed, clause};

pub use drizzle_core::builder::{
    IntoSelectQuery, SelectForSet, SelectFromSet, SelectGroupSet, SelectHavingSet, SelectInitial,
    SelectJoinSet, SelectLimitSet, SelectOffsetSet, SelectOrderSet, SelectSetOpSet, SelectWhereSet,
};

/// Builder state after an index hint on the FROM table.
///
/// The FROM table takes one hint; `Kind` records which one.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectIndexHintSet<Kind>(PhantomData<Kind>);

impl<Kind> ExecutableState for SelectIndexHintSet<Kind> {
    type Rows<R: RowCount> = R;
}

impl<Kind> OrderAllowed for SelectIndexHintSet<Kind> {
    type By = ByRows;
}

impl<Kind> OffsetAllowed for SelectIndexHintSet<Kind> {
    const AFTER_LIMIT: bool = false;
}

macro_rules! index_hint_allows {
    ($($clause:ident),+) => {
        $(impl<Kind> ClauseAllowed<clause::$clause> for SelectIndexHintSet<Kind> {})+
    };
}

index_hint_allows!(Join, Where, GroupBy, Limit, Compound, Source, Lock);

drizzle_core::state_traits!([Kind] SelectIndexHintSet<Kind>);

/// A `MySQL` `SELECT` being built: a [`QueryBuilder`]
/// in one of the `Select*` states.
///
/// `State` limits which clause can come next. `Table` is the source added
/// last (a bare-table `.join(...)` derives its `ON` condition from it).
/// `Marker` records the selection, the FROM/JOIN scope and the sources each
/// clause reads; `Row` is the decoded row type; `Grouped` lists the
/// `GROUP BY` columns. With these the compiler rejects columns that are not
/// in scope or not grouped, at the method that runs the query.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::desc;
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select((users.id, users.name))
///     .from(users)
///     .r#where(eq(users.name, "Alice"))
///     .order_by(desc(users.id))
///     .limit(10)
///     .offset(20);
/// assert_eq!(
///     query.to_sql().sql(),
///     "SELECT `users`.`id`, `users`.`name` FROM `users` WHERE `users`.`name` = ? ORDER BY `users`.`id` DESC LIMIT ? OFFSET ?"
/// );
/// ```
pub type SelectBuilder<'a, Schema, State, Table = (), Marker = (), Row = (), Grouped = ()> =
    QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>;

drizzle_core::builder_methods! {
    (SelectBuilder query ['a] 'a MySQLValue<'a>; MySQLSchemaType)
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(()).from(users);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`id`, `users`.`name`, `users`.`active` FROM `users`"
    /// );
    /// ```
    from;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let query = db
    ///     .select((users.name, posts.title))
    ///     .from(users)
    ///     .join((posts, eq(posts.user_id, users.id)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`name`, `posts`.`title` FROM `users` JOIN `posts` ON `posts`.`user_id` = `users`.`id`"
    /// );
    /// ```
    joins;
    lateral_joins;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::{and, eq, gt};
    ///
    /// let query = db
    ///     .select(users.id)
    ///     .from(users)
    ///     .r#where(and(eq(users.name, "Alice"), gt(users.id, 10_u64)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`id` FROM `users` WHERE (`users`.`name` = ? AND `users`.`id` > ?)"
    /// );
    /// ```
    r#where;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::{count, gt};
    ///
    /// let query = db
    ///     .select((posts.user_id, count(posts.id)))
    ///     .from(posts)
    ///     .group_by(posts.user_id)
    ///     .having(gt(count(posts.id), 5));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `posts`.`user_id`, COUNT(`posts`.`id`) FROM `posts` GROUP BY `posts`.`user_id` HAVING COUNT(`posts`.`id`) > ?"
    /// );
    /// ```
    group_by;
    having;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::{asc, desc};
    ///
    /// let query = db
    ///     .select(users.name)
    ///     .from(users)
    ///     .order_by((asc(users.name), desc(users.id)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`name` FROM `users` ORDER BY `users`.`name` ASC, `users`.`id` DESC"
    /// );
    ///
    /// let query = db
    ///     .select(users.name)
    ///     .from(users)
    ///     .union_all(db.select(posts.title).from(posts))
    ///     .order_by(users.name);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`name` FROM `users` UNION ALL SELECT `posts`.`title` FROM `posts` ORDER BY `name`"
    /// );
    /// ```
    order_by;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(users.id).from(users).limit(5);
    /// assert_eq!(query.to_sql().sql(), "SELECT `users`.`id` FROM `users` LIMIT ?");
    /// ```
    limit;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(users.id).from(users).limit(10).offset(20);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`id` FROM `users` LIMIT ? OFFSET ?"
    /// );
    /// ```
    offset;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .select(users.name)
    ///     .from(users)
    ///     .union(db.select(posts.title).from(posts));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`name` FROM `users` UNION SELECT `posts`.`title` FROM `posts`"
    /// );
    /// ```
    set_operations;
    all_set_operations;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(users.id).from(users).limit(2).for_update().skip_locked();
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`id` FROM `users` LIMIT ? FOR UPDATE SKIP LOCKED"
    /// );
    /// ```
    locks;
    alias;
}

drizzle_core::select_query_traits!(QueryBuilder, MySQLValue);

macro_rules! index_hint_methods {
    ($($(#[$doc:meta])* $name:ident $kind:ident;)+) => {
        impl<'a, S, T, M, R, G> SelectBuilder<'a, S, SelectFromSet, T, M, R, G>
        where
            T: MySQLTable<'a>,
        {
            $(
                $(#[$doc])*
                #[must_use]
                pub fn $name<Indexes>(
                    self,
                    indexes: Indexes,
                ) -> SelectBuilder<'a, S, SelectIndexHintSet<$kind>, T, M, R, G>
                where
                    Indexes: IndexHintList<'a, T>,
                {
                    SelectBuilder::from_sql(self.sql.append(index_hint::<T, _, $kind>(&indexes)))
                }
            )+
        }
    };
}

index_hint_methods! {
    /// Adds `USE INDEX (..)` to the FROM table: `MySQL` only considers these
    /// indexes.
    ///
    /// Pass one `#[MySQLIndex]` index of this table, or a tuple of up to
    /// eight. An index of another table does not compile. Only one hint can
    /// be added, right after `from`. To hint a joined table, use
    /// [`MySQLIndexHintExt`](crate::index_hint::MySQLIndexHintExt).
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(users.id).from(users).use_index(UsersNameIdx::new());
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "SELECT `users`.`id` FROM `users` USE INDEX (`users_name_idx`)"
    /// );
    /// ```
    use_index UseIndex;
    /// Adds `FORCE INDEX (..)` to the FROM table: `MySQL` scans the table only
    /// if none of these indexes can be used. See
    /// [`use_index`](Self::use_index).
    force_index ForceIndex;
    /// Adds `IGNORE INDEX (..)` to the FROM table: `MySQL` does not use these
    /// indexes. See [`use_index`](Self::use_index).
    ignore_index IgnoreIndex;
}

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_core::SQL;

    #[test]
    fn test_select_builder_creation() {
        let builder = SelectBuilder::<(), SelectInitial>::from_sql(SQL::raw("SELECT *"));

        assert_eq!(builder.sql.sql(), "SELECT *");
    }
}
