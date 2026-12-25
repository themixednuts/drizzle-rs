//! Query builders for `SQLite` statements.
//!
//! [`QueryBuilder`] builds `SELECT`, `INSERT`, `UPDATE`, `DELETE` and `WITH`
//! statements as SQL text plus bound parameters, without a connection. The driver integrations in the `drizzle` crate wrap
//! it to run the statements. Each statement kind has a submodule with its
//! builder states.

// Re-export common enums and traits from core
pub use drizzle_core::builder::{BuilderInit, CTEInit, ExecutableState};
pub use drizzle_core::{
    OrderBy, SQL, ToSQL,
    traits::{SQLSchema, SQLTable},
};

// Local imports
use crate::{common::SQLiteSchemaType, values::SQLiteValue};
use core::marker::PhantomData;
use select::StartState;

// Import modules - these provide specific builder types
pub mod cte;
pub mod delete;
pub mod insert;
pub mod select;
pub mod update;

// Re-export CTE types
pub use cte::{CTEDefinition, CTEView};

// Export state markers for easier use
pub use delete::{DeleteInitial, DeleteReturningSet, DeleteWhereSet};
pub use insert::{
    InsertColumnsSet, InsertDoUpdateSet, InsertInitial, InsertOnConflictSet, InsertReturningSet,
    InsertValuesSet, OnConflictBuilder,
};
pub use select::{
    SelectFromSet, SelectGroupSet, SelectHavingSet, SelectInitial, SelectJoinSet, SelectLimitSet,
    SelectOffsetSet, SelectOrderSet, SelectSetOpSet, SelectWhereSet,
};
pub use update::{UpdateInitial, UpdateReturningSet, UpdateSetClauseSet, UpdateWhereSet};

/// Builds `SQLite` statements as SQL plus bound parameters, without a connection.
///
/// Create one with [`QueryBuilder::new`], then start a statement with
/// [`select`](QueryBuilder::select), [`insert`](QueryBuilder::insert),
/// [`update`](QueryBuilder::update), [`delete`](QueryBuilder::delete) or
/// [`with`](QueryBuilder::with). Each call returns a builder whose type
/// tracks the clauses added so far, so out-of-order clauses (such as
/// `.where()` before `.from()`) do not compile. Call `.to_sql()` to get the
/// statement. The driver crates wrap this builder to run the query.
///
/// `Schema` is the schema type from `#[derive(SQLiteSchema)]`. The other
/// type parameters are builder state and are inferred.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_crate.txt")]
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select((user.id, user.name))
///     .from(user)
///     .r#where(eq(user.name, "Alice"));
///
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"SELECT "users"."id", "users"."name" FROM "users" WHERE "users"."name" = ?"#
/// );
/// ```
#[derive(Debug, Clone, Default)]
pub struct QueryBuilder<
    'a,
    Schema = (),
    State = (),
    Table = (),
    Marker = (),
    Row = (),
    Grouped = (),
> {
    /// The SQL built so far.
    pub sql: SQL<'a, SQLiteValue<'a>>,
    schema: PhantomData<Schema>,
    state: PhantomData<State>,
    table: PhantomData<Table>,
    marker: PhantomData<Marker>,
    row: PhantomData<Row>,
    grouped: PhantomData<Grouped>,
}

//------------------------------------------------------------------------------
// QueryBuilder Implementation
//------------------------------------------------------------------------------

impl<'a, Schema, State, Table, Marker, Row, Grouped> ToSQL<'a, SQLiteValue<'a>>
    for QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
{
    fn to_sql(&self) -> SQL<'a, SQLiteValue<'a>> {
        self.sql.clone()
    }

    fn into_sql(self) -> SQL<'a, SQLiteValue<'a>> {
        self.sql
    }
}

impl<'a, Schema, State, Table, Marker, Row, Grouped>
    QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
{
    pub(crate) const fn from_sql(sql: SQL<'a, SQLiteValue<'a>>) -> Self {
        Self {
            sql,
            schema: PhantomData,
            state: PhantomData,
            table: PhantomData,
            marker: PhantomData,
            row: PhantomData,
            grouped: PhantomData,
        }
    }
}

impl<'a> QueryBuilder<'a> {
    /// Creates a query builder for schema `S`.
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let db = QueryBuilder::new::<Schema>();
    /// let query = db.select(()).from(user);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id", "users"."name", "users"."email" FROM "users""#
    /// );
    /// ```
    #[must_use]
    pub const fn new<S>() -> QueryBuilder<'a, S, BuilderInit> {
        QueryBuilder::from_sql(SQL::empty())
    }
}

drizzle_core::builder_methods! {
    (QueryBuilder query ['a] 'a SQLiteValue<'a>; SQLiteSchemaType)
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
    /// ```
    start;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.insert(user).values([InsertUser::new("Alice")]);
    /// assert_eq!(query.to_sql().sql(), r#"INSERT INTO "users" ("name") VALUES (?)"#);
    /// ```
    start_insert;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(user.id).from(user).comment("list-users");
    /// assert_eq!(query.to_sql().sql(), r#"/*list-users*/ SELECT "users"."id" FROM "users""#);
    /// ```
    comments;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_crate.txt")]
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let prepared = db
    ///     .select(user.id)
    ///     .from(user)
    ///     .r#where(eq(user.name, user.name.placeholder("name")))
    ///     .prepare();
    /// assert_eq!(prepared.sql(), r#"SELECT "users"."id" FROM "users" WHERE "users"."name" = :name"#);
    /// ```
    prepare;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_query_builder_new() {
        let qb = QueryBuilder::new::<()>();
        let sql = qb.to_sql();
        assert_eq!(sql.sql(), "");
        assert_eq!(sql.params().count(), 0);
    }

    #[test]
    fn test_builder_init_type() {
        let _state = BuilderInit;
    }
}
