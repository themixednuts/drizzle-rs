//! `DELETE` builder states and clause methods.
//!
//! [`DeleteBuilder`] is the builder returned by `QueryBuilder::delete`.
//! `WHERE` and `RETURNING` may only read the table being deleted from; this
//! is checked at the method call.

use crate::values::PostgresValue;

//------------------------------------------------------------------------------
// Type State Markers
//------------------------------------------------------------------------------

pub use drizzle_core::builder::{DeleteInitial, DeleteReturningSet, DeleteWhereSet};

//------------------------------------------------------------------------------
// DeleteBuilder Definition
//------------------------------------------------------------------------------

/// A `PostgreSQL` `DELETE` being built: a [`QueryBuilder`](super::QueryBuilder)
/// in one of the `Delete*` states.
///
/// Add `WHERE` (required; `r#where(true)` deletes every row), then
/// optionally `RETURNING`.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_crate.txt")]
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::expr::gt;
///
/// let query = db
///     .delete(user)
///     .r#where(gt(user.id, 10))
///     .returning(user.id);
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"DELETE FROM "users" WHERE "users"."id" > $1 RETURNING "users"."id""#
/// );
/// # }
/// ```
pub type DeleteBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (DeleteBuilder query ['a] 'a PostgresValue<'a>; ())
    ///
    /// ```compile_fail
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// // `posts` is not part of this statement.
    /// let query = db.delete(user).r#where(eq(post.id, 1));
    /// # }
    /// ```
    delete_where;
}

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_core::{SQL, ToSQL};

    #[test]
    fn test_delete_builder_creation() {
        let builder =
            DeleteBuilder::<(), DeleteInitial, ()>::from_sql(SQL::raw("DELETE FROM test"));

        assert_eq!(builder.to_sql().sql(), "DELETE FROM test");
    }
}
