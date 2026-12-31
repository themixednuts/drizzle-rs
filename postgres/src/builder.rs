//! Query builders for `PostgreSQL` statements.
//!
//! [`QueryBuilder`] builds `SELECT`, `INSERT`, `UPDATE`, `DELETE`, `WITH` and
//! `REFRESH MATERIALIZED VIEW` statements as SQL text plus bound parameters,
//! without a connection. The driver integrations in the `drizzle` crate wrap
//! it to run the statements. Each statement kind has a submodule with its
//! builder states.

// Re-export common enums and traits from core
pub use drizzle_core::builder::{BuilderInit, CTEInit, ExecutableState};
pub use drizzle_core::{
    OrderBy, SQL, ToSQL, Token, helpers,
    traits::{SQLSchema, SQLTable},
};

// Local imports
use crate::{common::PostgresSchemaType, values::PostgresValue};
use core::marker::PhantomData;
use select::StartState;

// Import modules - these provide specific builder types
pub mod cte;
pub mod delete;
pub mod insert;
pub mod refresh;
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
pub use refresh::{
    RefreshConcurrently, RefreshInitial, RefreshMaterializedView, RefreshWithNoData,
    refresh_materialized_view,
};
pub use select::{
    SelectForSet, SelectFromSet, SelectGroupSet, SelectHavingSet, SelectInitial, SelectJoinSet,
    SelectLimitSet, SelectOffsetSet, SelectOrderSet, SelectSetOpSet, SelectWhereSet,
};
pub use update::{
    UpdateFromSet, UpdateInitial, UpdateReturningSet, UpdateSetClauseSet, UpdateWhereSet,
};

// Re-export SQLViewInfo for convenience when using refresh_materialized_view
pub use drizzle_core::traits::SQLViewInfo;

/// Builds `PostgreSQL` statements as SQL plus bound parameters, without a connection.
///
/// Create one with [`QueryBuilder::new`], then start a statement with
/// [`select`](QueryBuilder::select), [`insert`](QueryBuilder::insert),
/// [`update`](QueryBuilder::update), [`delete`](QueryBuilder::delete) or
/// [`with`](QueryBuilder::with). Each call returns a builder whose type
/// tracks the clauses added so far, so out-of-order clauses (such as
/// `.where()` before `.from()`) do not compile. Call `.to_sql()` to get the
/// statement. The driver crates wrap this builder to run the query.
///
/// `Schema` is the schema type from `#[derive(PostgresSchema)]`. The other
/// type parameters are builder state and are inferred.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("doctest_crate.txt")]
#[doc = include_str!("doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select((user.id, user.name))
///     .from(user)
///     .r#where(eq(user.name, "Alice"));
///
/// assert_eq!(
///     query.to_sql().sql(),
///     r#"SELECT "users"."id", "users"."name" FROM "users" WHERE "users"."name" = $1"#
/// );
/// # }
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
    pub sql: SQL<'a, PostgresValue<'a>>,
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

impl<'a, Schema, State, Table, Marker, Row, Grouped> ToSQL<'a, PostgresValue<'a>>
    for QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
{
    fn to_sql(&self) -> SQL<'a, PostgresValue<'a>> {
        self.sql.clone()
    }

    fn into_sql(self) -> SQL<'a, PostgresValue<'a>> {
        self.sql
    }
}

impl<'a, Schema, State, Table, Marker, Row, Grouped>
    QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
{
    pub(crate) const fn from_sql(sql: SQL<'a, PostgresValue<'a>>) -> Self {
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
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
    /// let db = QueryBuilder::new::<Schema>();
    /// let query = db.select(()).from(user);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id", "users"."name", "users"."email" FROM "users""#
    /// );
    /// # }
    /// ```
    #[must_use]
    pub const fn new<S>() -> QueryBuilder<'a, S, BuilderInit> {
        QueryBuilder::from_sql(SQL::empty())
    }
}

impl<'a, Schema, State: StartState> QueryBuilder<'a, Schema, State> {
    /// Starts a `SELECT DISTINCT ON (...)`, which keeps one row per distinct
    /// value of `on`.
    ///
    /// The first row of each group wins, so add an `order_by` that starts
    /// with the `on` columns to choose which row is kept.
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
    /// let query = db
    ///     .select_distinct_on(user.email, (user.id, user.email))
    ///     .from(user)
    ///     .order_by(user.email);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT DISTINCT ON ("users"."email") "users"."id", "users"."email" FROM "users" ORDER BY "users"."email""#
    /// );
    /// # }
    /// ```
    pub fn select_distinct_on<On, Columns>(
        &self,
        on: On,
        columns: Columns,
    ) -> select::SelectBuilder<
        'a,
        Schema,
        select::SelectInitial,
        (),
        Columns::Marker,
        (),
        drizzle_core::row::DistinctOnRows,
    >
    where
        On: ToSQL<'a, PostgresValue<'a>>,
        Columns: ToSQL<'a, PostgresValue<'a>> + drizzle_core::IntoSelectTarget,
    {
        QueryBuilder::from_sql(helpers::start_statement(
            &self.sql,
            select_distinct_on(on, columns),
        ))
    }
}

drizzle_core::builder_methods! {
    (QueryBuilder query ['a] 'a PostgresValue<'a>; PostgresSchemaType)
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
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
    start;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
    /// let query = db.insert(user).values([InsertUser::new("Alice")]);
    /// assert_eq!(query.to_sql().sql(), r#"INSERT INTO "users" ("name") VALUES ($1)"#);
    /// # }
    /// ```
    start_insert;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
    /// let query = db.select(user.id).from(user).comment("list-users");
    /// assert_eq!(query.to_sql().sql(), r#"/*list-users*/ SELECT "users"."id" FROM "users""#);
    /// # }
    /// ```
    comments;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("doctest_crate.txt")]
    #[doc = include_str!("doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let prepared = db
    ///     .select(user.id)
    ///     .from(user)
    ///     .r#where(eq(user.name, user.name.placeholder("name")))
    ///     .prepare();
    /// assert_eq!(prepared.sql(), r#"SELECT "users"."id" FROM "users" WHERE "users"."name" = $1"#);
    /// # }
    /// ```
    prepare;
}

/// Renders `SELECT DISTINCT ON (on) columns`.
fn select_distinct_on<'a, On, Columns>(on: On, columns: Columns) -> SQL<'a, PostgresValue<'a>>
where
    On: ToSQL<'a, PostgresValue<'a>>,
    Columns: ToSQL<'a, PostgresValue<'a>>,
{
    SQL::from_iter([Token::SELECT, Token::DISTINCT, Token::ON, Token::LPAREN])
        .append(on.into_sql())
        .push(Token::RPAREN)
        .append(columns.into_sql())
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
