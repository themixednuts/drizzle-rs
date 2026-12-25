//! `UPDATE` builder states and clause methods.
//!
//! [`UpdateBuilder`] is the builder returned by `QueryBuilder::update`. Its
//! state parameter only allows steps in SQL order: `SET`, then `FROM`,
//! `WHERE` and `RETURNING`. Column checks on `WHERE` and `RETURNING` happen
//! at the method call: they may only read the updated table and the `FROM`
//! source.

use crate::common::PostgresSchemaType;
use crate::values::PostgresValue;

//------------------------------------------------------------------------------
// Type State Markers
//------------------------------------------------------------------------------

pub use drizzle_core::builder::{
    UpdateFromSet, UpdateInitial, UpdateReturningSet, UpdateSetClauseSet, UpdateWhereSet,
};

//------------------------------------------------------------------------------
// UpdateBuilder Definition
//------------------------------------------------------------------------------

/// A `PostgreSQL` `UPDATE` being built: a [`QueryBuilder`](super::QueryBuilder)
/// in one of the `Update*` states.
///
/// Start with `.set(update_model)`, optionally add `FROM`, then `WHERE`
/// (required; `r#where(true)` updates every row), then optionally
/// `RETURNING`.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_crate.txt")]
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .update(user)
///     .set(UpdateUser::default().with_name("Bob"))
///     .r#where(eq(user.id, 1))
///     .returning(user.id);
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"UPDATE "users" SET "name" = $1 WHERE "users"."id" = $2 RETURNING "users"."id""#
/// );
/// # }
/// ```
pub type UpdateBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (UpdateBuilder query ['a] 'a PostgresValue<'a>; PostgresSchemaType)
    update_set;
    update_where;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let query = db
    ///     .update(user)
    ///     .set(UpdateUser::default().with_name("Author"))
    ///     .from(post)
    ///     .r#where(eq(post.author_id, user.id));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"UPDATE "users" SET "name" = $1 FROM "posts" WHERE "posts"."author_id" = "users"."id""#
    /// );
    /// # }
    /// ```
    update_from;
}

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_core::{SQL, ToSQL};

    #[test]
    fn test_update_builder_creation() {
        let builder = UpdateBuilder::<(), UpdateInitial, ()>::from_sql(SQL::raw("UPDATE test"));

        assert_eq!(builder.to_sql().sql(), "UPDATE test");
    }
}
