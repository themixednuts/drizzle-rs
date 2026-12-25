//! `SELECT` builder states and clause methods.
//!
//! [`SelectBuilder`] is the builder returned by `QueryBuilder::select`. Its
//! state parameter only allows clauses in SQL order: `FROM`, joins, `WHERE`,
//! `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, `OFFSET`, then row locks.

use super::QueryBuilder;
use crate::common::PostgresSchemaType;
use crate::values::PostgresValue;

pub use drizzle_core::builder::{
    IntoSelectQuery, SelectForSet, SelectFromSet, SelectGroupSet, SelectHavingSet, SelectInitial,
    SelectJoinSet, SelectLimitSet, SelectOffsetSet, SelectOrderSet, SelectSetOpSet, SelectWhereSet,
};

drizzle_core::state_traits!();

/// A `PostgreSQL` `SELECT` being built: a [`QueryBuilder`]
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
#[doc = include_str!("../doctest_crate.txt")]
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::desc;
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select((user.id, user.name))
///     .from(user)
///     .r#where(eq(user.name, "Alice"))
///     .order_by(desc(user.id))
///     .limit(10)
///     .offset(20);
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"SELECT "users"."id", "users"."name" FROM "users" WHERE "users"."name" = $1 ORDER BY "users"."id" DESC LIMIT $2 OFFSET $3"#
/// );
/// # }
/// ```
pub type SelectBuilder<'a, Schema, State, Table = (), Marker = (), Row = (), Grouped = ()> =
    QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>;

drizzle_core::builder_methods! {
    (SelectBuilder query ['a] 'a PostgresValue<'a>; PostgresSchemaType)
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(()).from(user);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id", "users"."name", "users"."email" FROM "users""#
    /// );
    /// # }
    /// ```
    from;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let query = db
    ///     .select((user.name, post.title))
    ///     .from(user)
    ///     .join((post, eq(post.author_id, user.id)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name", "posts"."title" FROM "users" JOIN "posts" ON "posts"."author_id" = "users"."id""#
    /// );
    /// # }
    /// ```
    joins;
    full_joins;
    lateral_joins;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::{and, eq, gt};
    ///
    /// let query = db
    ///     .select(user.id)
    ///     .from(user)
    ///     .r#where(and(eq(user.name, "Alice"), gt(user.id, 10)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id" FROM "users" WHERE ("users"."name" = $1 AND "users"."id" > $2)"#
    /// );
    /// # }
    /// ```
    r#where;
    ///
    /// `PostgreSQL` allows selecting the other columns of a table grouped by
    /// its primary key too.
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::{count, gt};
    ///
    /// let query = db
    ///     .select((post.author_id, count(post.id)))
    ///     .from(post)
    ///     .group_by(post.author_id)
    ///     .having(gt(count(post.id), 5));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "posts"."author_id", COUNT("posts"."id") FROM "posts" GROUP BY "posts"."author_id" HAVING COUNT("posts"."id") > $1"#
    /// );
    /// # }
    /// ```
    group_by;
    having;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::{asc, desc};
    ///
    /// let query = db
    ///     .select(user.name)
    ///     .from(user)
    ///     .order_by((asc(user.name), desc(user.id)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name" FROM "users" ORDER BY "users"."name" ASC, "users"."id" DESC"#
    /// );
    ///
    /// let query = db
    ///     .select(user.name)
    ///     .from(user)
    ///     .union_all(db.select(post.title).from(post))
    ///     .order_by(user.name);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name" FROM "users" UNION ALL SELECT "posts"."title" FROM "posts" ORDER BY "name""#
    /// );
    /// # }
    /// ```
    order_by;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(user.id).from(user).limit(5);
    /// assert_eq!(query.to_sql().sql(), r#"SELECT "users"."id" FROM "users" LIMIT $1"#);
    /// # }
    /// ```
    limit;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(user.id).from(user).limit(10).offset(20);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id" FROM "users" LIMIT $1 OFFSET $2"#
    /// );
    /// # }
    /// ```
    offset;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .select(user.name)
    ///     .from(user)
    ///     .union(db.select(post.title).from(post));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name" FROM "users" UNION SELECT "posts"."title" FROM "posts""#
    /// );
    /// # }
    /// ```
    set_operations;
    all_set_operations;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(user.id).from(user).for_update().skip_locked();
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id" FROM "users" FOR UPDATE SKIP LOCKED"#
    /// );
    ///
    /// use drizzle::core::expr::eq;
    ///
    /// let query = db
    ///     .select((user.id, post.id))
    ///     .from(user)
    ///     .join((post, eq(post.author_id, user.id)))
    ///     .for_update()
    ///     .of(user);
    /// assert!(query.to_sql().sql().ends_with(r#"FOR UPDATE OF "users""#));
    /// # }
    /// ```
    locks;
    key_locks;
    alias;
}

drizzle_core::select_query_traits!(QueryBuilder, PostgresValue);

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
