//! `INSERT` builder states and clause methods.
//!
//! [`InsertBuilder`] is the builder returned by `QueryBuilder::insert`. Its
//! state parameter only allows steps in SQL order: rows (`VALUES` or a
//! `SELECT`), then `ON CONFLICT`, then `RETURNING`.

use crate::common::SQLiteSchemaType;
use crate::values::SQLiteValue;
use drizzle_core::builder::{
    ConflictColumnsTarget, OnConflictBuilder as CoreOnConflictBuilder, OnConflictOutput,
};
use drizzle_core::{ConflictTarget, SQL, SQLChunk, SQLTable, Token};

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
/// Created by [`InsertBuilder::on_conflict()`].
/// Call [`do_nothing()`](Self::do_nothing) or [`do_update()`](Self::do_update)
/// to complete the clause.
pub type OnConflictBuilder<'a, S, T> = CoreOnConflictBuilder<
    'a,
    SQLiteValue<'a>,
    S,
    T,
    ConflictColumnsTarget<'a, SQLiteValue<'a>>,
    SQLiteOnConflictOutput,
>;

#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SQLiteOnConflictOutput;

impl<'a, S, T> OnConflictOutput<'a, SQLiteValue<'a>, S, T> for SQLiteOnConflictOutput
where
    T: SQLTable<'a, SQLiteSchemaType, SQLiteValue<'a>>,
{
    type OnConflictSet = InsertBuilder<'a, S, InsertOnConflictSet, T>;
    type DoUpdateSet = InsertBuilder<'a, S, InsertDoUpdateSet, T>;
    type Update = T::Update;

    fn on_conflict(sql: SQL<'a, SQLiteValue<'a>>) -> Self::OnConflictSet {
        InsertBuilder::from_sql(sql)
    }

    fn do_update(sql: SQL<'a, SQLiteValue<'a>>) -> Self::DoUpdateSet {
        InsertBuilder::from_sql(sql)
    }
}

//------------------------------------------------------------------------------
// InsertBuilder Definition
//------------------------------------------------------------------------------

/// A `SQLite` `INSERT` being built: a [`QueryBuilder`](super::QueryBuilder)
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
///     r#"INSERT INTO "users" ("name") VALUES (?), (?) ON CONFLICT DO NOTHING RETURNING "users"."id""#
/// );
/// ```
pub type InsertBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (InsertBuilder query ['a] 'a SQLiteValue<'a>; SQLiteSchemaType)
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
    ///     r#"INSERT INTO "users" ("name") VALUES (?), (?)"#
    /// );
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
    ///     r#"INSERT INTO "users" ("name") VALUES (?) RETURNING "users"."id", "users"."name""#
    /// );
    /// ```
    returning;
}

impl<'a, S, T> InsertBuilder<'a, S, InsertValuesSet, T> {
    /// Starts `ON CONFLICT (columns)`, handling rows that would violate a
    /// unique constraint on the target.
    ///
    /// The target is a primary-key column, a unique column, a unique
    /// constraint or a unique index of the table; anything else does not
    /// compile. For a partial index, its `WHERE` is repeated after the target.
    /// Finish with `.do_nothing()` or `.do_update(update_model)`.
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
    ///     r#"INSERT INTO "users" ("name", "email") VALUES (?, ?) ON CONFLICT ("email") DO UPDATE SET "name" = ?"#
    /// );
    /// ```
    pub fn on_conflict<C: ConflictTarget<T>>(self, target: C) -> OnConflictBuilder<'a, S, T> {
        let columns = target.conflict_columns();
        let target_where = target.conflict_where_clause().map(SQL::raw);
        let target_sql = SQL::join(columns.iter().map(|c| SQL::ident(*c)), Token::COMMA);
        OnConflictBuilder::new(
            before_upsert(self.sql),
            ConflictColumnsTarget::new(target_sql),
        )
        .with_target_where_sql(target_where)
    }

    /// Adds `ON CONFLICT DO NOTHING` with no target: rows that violate any
    /// unique or primary key constraint are skipped.
    #[must_use]
    pub fn on_conflict_do_nothing(self) -> InsertBuilder<'a, S, InsertOnConflictSet, T> {
        let conflict_sql = SQL::from_iter([Token::ON, Token::CONFLICT, Token::DO, Token::NOTHING]);
        InsertBuilder::from_sql(before_upsert(self.sql).append(conflict_sql))
    }
}

/// Ends an `INSERT ... SELECT` so an upsert clause can follow it.
///
/// When the final `SELECT` ends in its `FROM` clause, SQLite parses the `ON`
/// of `ON CONFLICT` as a join constraint and rejects the statement. A
/// trailing `WHERE true` closes the `SELECT`, as SQLite's documentation
/// recommends. Inserts from VALUES, and `SELECT`s that already end in a
/// `WHERE`, `GROUP BY`, `HAVING`, `WINDOW`, `ORDER BY` or `LIMIT`, are
/// returned unchanged.
///
/// `DEFAULT VALUES` cannot be followed by an upsert clause at all. A `NULL`
/// rowid inserts the same row.
fn before_upsert<'a>(mut sql: SQL<'a, SQLiteValue<'a>>) -> SQL<'a, SQLiteValue<'a>> {
    if let [
        ..,
        SQLChunk::Token(Token::DEFAULT),
        SQLChunk::Token(Token::VALUES),
    ] = sql.chunks.as_slice()
    {
        sql.chunks.truncate(sql.chunks.len() - 2);
        return sql
            .append(SQL::raw("rowid").parens())
            .push(Token::VALUES)
            .append(SQL::from(Token::NULL).parens());
    }

    let mut depth = 0usize;
    let mut ends_in_from = false;
    for chunk in &sql.chunks {
        match chunk {
            SQLChunk::Token(Token::LPAREN) => depth += 1,
            SQLChunk::Token(Token::RPAREN) => depth = depth.saturating_sub(1),
            SQLChunk::Token(Token::SELECT) if depth == 0 => ends_in_from = false,
            SQLChunk::Token(Token::FROM) if depth == 0 => ends_in_from = true,
            SQLChunk::Token(
                Token::WHERE
                | Token::GROUP
                | Token::HAVING
                | Token::WINDOW
                | Token::ORDER
                | Token::LIMIT,
            ) if depth == 0 => ends_in_from = false,
            _ => {}
        }
    }
    if ends_in_from {
        sql.push(Token::WHERE).append(SQL::raw("true"))
    } else {
        sql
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
