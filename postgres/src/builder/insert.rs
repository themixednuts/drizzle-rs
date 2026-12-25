//! `INSERT` builder states and clause methods.
//!
//! [`InsertBuilder`] is the builder returned by `QueryBuilder::insert`. Its
//! state parameter only allows steps in SQL order: rows (`VALUES` or a
//! `SELECT`), then `ON CONFLICT`, then `RETURNING`.

use crate::common::PostgresSchemaType;
use crate::values::PostgresValue;
use drizzle_core::builder::{
    OnConflictBuilder as CoreOnConflictBuilder, OnConflictOutput, PostgresConflictTarget,
};
use drizzle_core::{ConflictTarget, NamedConstraint, SQL, SQLTable, Token};

//------------------------------------------------------------------------------
// Type State Markers
//------------------------------------------------------------------------------

pub use drizzle_core::builder::{
    InsertColumnsSet, InsertDoUpdateSet, InsertInitial, InsertOnConflictSet, InsertReturningSet,
    InsertValuesSet,
};

//------------------------------------------------------------------------------
// OnConflictBuilder
//------------------------------------------------------------------------------

/// The `ON CONFLICT` target of an `INSERT`, waiting for its action.
///
/// Created by [`InsertBuilder::on_conflict()`] or
/// [`InsertBuilder::on_conflict_on_constraint()`].
/// Call [`do_nothing()`](Self::do_nothing) or [`do_update()`](Self::do_update)
/// to complete the clause.
pub type OnConflictBuilder<'a, S, T> = CoreOnConflictBuilder<
    'a,
    PostgresValue<'a>,
    S,
    T,
    PostgresConflictTarget<'a, PostgresValue<'a>>,
    PostgresOnConflictOutput,
>;

#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresOnConflictOutput;

impl<'a, S, T> OnConflictOutput<'a, PostgresValue<'a>, S, T> for PostgresOnConflictOutput
where
    T: SQLTable<'a, PostgresSchemaType, PostgresValue<'a>>,
{
    type OnConflictSet = InsertBuilder<'a, S, InsertOnConflictSet, T>;
    type DoUpdateSet = InsertBuilder<'a, S, InsertDoUpdateSet, T>;
    type Update = T::Update;

    fn on_conflict(sql: SQL<'a, PostgresValue<'a>>) -> Self::OnConflictSet {
        InsertBuilder::from_sql(sql)
    }

    fn do_update(sql: SQL<'a, PostgresValue<'a>>) -> Self::DoUpdateSet {
        InsertBuilder::from_sql(sql)
    }
}

//------------------------------------------------------------------------------
// InsertBuilder Definition
//------------------------------------------------------------------------------

/// A `PostgreSQL` `INSERT` being built: a [`QueryBuilder`](super::QueryBuilder)
/// in one of the `Insert*` states.
///
/// Rows come from `.values(...)` (the table's generated `Insert*` model) or
/// from `.select(...)`. Then add `ON CONFLICT` handling and `RETURNING` as
/// needed. `State` allows only these steps, in this order.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_crate.txt")]
#[doc = include_str!("../doctest_setup.txt")]
/// let query = db
///     .insert(user)
///     .values([InsertUser::new("Alice"), InsertUser::new("Bob")])
///     .on_conflict_do_nothing()
///     .returning(user.id);
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"INSERT INTO "users" ("name") VALUES ($1), ($2) ON CONFLICT DO NOTHING RETURNING "users"."id""#
/// );
/// # }
/// ```
pub type InsertBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (InsertBuilder query ['a] 'a PostgresValue<'a>; PostgresSchemaType)
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(user)
    ///     .values([InsertUser::new("Alice"), InsertUser::new("Bob")]);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name") VALUES ($1), ($2)"#
    /// );
    /// # }
    /// ```
    insert_rows;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(post)
    ///     .columns((post.author_id, post.title))
    ///     .select(db.select((user.id, user.name)).from(user));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "posts" ("author_id", "title") SELECT "users"."id", "users"."name" FROM "users""#
    /// );
    /// # }
    /// ```
    insert_columns_rows;
    upsert_where;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(user)
    ///     .values([InsertUser::new("Alice")])
    ///     .returning((user.id, user.name));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name") VALUES ($1) RETURNING "users"."id", "users"."name""#
    /// );
    /// # }
    /// ```
    returning;
}

impl<'a, S, T> InsertBuilder<'a, S, InsertValuesSet, T> {
    /// Starts `ON CONFLICT (columns)`, handling rows that would violate a
    /// unique constraint on the target.
    ///
    /// The target is a primary-key column, a unique column, or a unique
    /// index (anything implementing `ConflictTarget<T>`, which the macros
    /// generate). Finish with `.do_nothing()` or `.do_update(update_model)`.
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(user)
    ///     .values([InsertUser::new("Alice").with_email("a@example.com")])
    ///     .on_conflict(user.email)
    ///     .do_update(UpdateUser::default().with_name("Alice"));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name", "email") VALUES ($1, $2) ON CONFLICT ("email") DO UPDATE SET "name" = $3"#
    /// );
    /// # }
    /// ```
    pub fn on_conflict<C: ConflictTarget<T>>(self, target: C) -> OnConflictBuilder<'a, S, T> {
        let columns = target.conflict_columns();
        let target_where = target.conflict_where_clause().map(SQL::raw);
        let target_sql = SQL::join(columns.iter().map(|c| SQL::ident(*c)), Token::COMMA);
        OnConflictBuilder::new(self.sql, PostgresConflictTarget::columns(target_sql))
            .with_target_where_sql(target_where)
    }

    /// Starts `ON CONFLICT ON CONSTRAINT name`, naming the unique constraint
    /// to handle.
    ///
    /// The target is a unique column or a named unique constraint (anything
    /// implementing `NamedConstraint<T>`, which the macros generate). A
    /// standalone unique index is not a constraint, so `PostgreSQL` rejects it
    /// here; use [`on_conflict`](Self::on_conflict) for indexes. Finish with
    /// `.do_nothing()` or `.do_update(update_model)`.
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(user)
    ///     .values([InsertUser::new("Alice")])
    ///     .on_conflict_on_constraint(user.email)
    ///     .do_nothing();
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name") VALUES ($1) ON CONFLICT ON CONSTRAINT "users_email_key" DO NOTHING"#
    /// );
    /// # }
    /// ```
    pub fn on_conflict_on_constraint<C: NamedConstraint<T>>(
        self,
        target: C,
    ) -> OnConflictBuilder<'a, S, T> {
        OnConflictBuilder::new(
            self.sql,
            PostgresConflictTarget::constraint(target.constraint_name()),
        )
    }

    /// Adds `ON CONFLICT DO NOTHING` with no target: rows that violate any
    /// unique or exclusion constraint are skipped.
    #[must_use]
    pub fn on_conflict_do_nothing(self) -> InsertBuilder<'a, S, InsertOnConflictSet, T> {
        let conflict_sql = SQL::from_iter([Token::ON, Token::CONFLICT, Token::DO, Token::NOTHING]);
        InsertBuilder::from_sql(self.sql.append(conflict_sql))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_core::{SQL, ToSQL};

    #[test]
    fn test_insert_builder_creation() {
        let builder =
            InsertBuilder::<(), InsertInitial, ()>::from_sql(SQL::raw("INSERT INTO test"));

        assert_eq!(builder.to_sql().sql(), "INSERT INTO test");
    }
}
