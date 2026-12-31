//! Typed `MySQL` query builder.
//!
//! Start with [`QueryBuilder::new`]. Each statement has its own builder
//! alias with its clause order: [`SelectBuilder`], [`InsertBuilder`],
//! [`UpdateBuilder`] and [`DeleteBuilder`].

use crate::{common::MySQLSchemaType, values::MySQLValue};
use core::marker::PhantomData;
use drizzle_core::{SQL, SQLTable, ToSQL};
use select::StartState;

pub use drizzle_core::builder::{BuilderInit, CTEInit, ExecutableState};

macro_rules! mutation_builder_methods {
    (
        $builder:ident,
        order_by: [$($order:ty),+ $(,)?] => $ordered:ty,
        limit: [$($limit:ty),+ $(,)?] => $limited:ty $(,)?
    ) => {
        $(
            impl<'a, S, T> $builder<'a, S, $order, T> {
                /// Adds ORDER BY, which sets the order rows are changed in.
                ///
                /// Mostly useful with `limit`. Only columns of the target table may be
                /// used.
                pub fn order_by<O, ScopeProof>(self, order: O) -> $builder<'a, S, $ordered, T>
                where
                    O: drizzle_core::ToSQL<'a, crate::values::MySQLValue<'a>>
                        + drizzle_core::expr::ExprSources,
                    O::Sources: drizzle_core::scope::RowSources
                        + drizzle_core::scope::SourcesIn<
                            drizzle_core::Cons<T, drizzle_core::Nil>,
                            ScopeProof,
                        >,
                {
                    $builder::from_sql(drizzle_core::helpers::order_by(self.sql, order.into_sql()))
                }
            }
        )+

        $(
            impl<'a, S, T> $builder<'a, S, $limit, T> {
                /// Adds LIMIT, which caps how many rows are changed.
                pub fn limit<P>(self, limit: P) -> $builder<'a, S, $limited, T>
                where
                    P: drizzle_core::PaginationArg<'a, crate::values::MySQLValue<'a>>,
                {
                    $builder::from_sql(drizzle_core::helpers::limit(self.sql, limit))
                }
            }
        )+
    };
}

pub mod cte;
pub mod delete;
pub mod insert;
pub mod select;
pub mod update;

pub use cte::{CTEDefinition, CTEView};
pub use delete::{DeleteBuilder, DeleteInitial, DeleteLimitSet, DeleteOrderSet, DeleteWhereSet};
pub use insert::{
    InsertBuilder, InsertColumnsSet, InsertIgnoreSet, InsertInitial, InsertOnDuplicateKeyUpdateSet,
    InsertValuesSet,
};
pub use select::{
    IntoSelectQuery, SelectBuilder, SelectForSet, SelectFromSet, SelectGroupSet, SelectHavingSet,
    SelectIndexHintSet, SelectInitial, SelectJoinSet, SelectLimitSet, SelectOffsetSet,
    SelectOrderSet, SelectSetOpSet, SelectWhereSet,
};
pub use update::{
    UpdateBuilder, UpdateInitial, UpdateLimitSet, UpdateOrderSet, UpdateSetClauseSet,
    UpdateWhereSet,
};

/// Builds `MySQL` statements as SQL plus bound parameters, without a connection.
///
/// Start with [`QueryBuilder::new`], then call [`select`](Self::select),
/// [`insert`](Self::insert), [`update`](Self::update),
/// [`delete`](Self::delete) or [`with`](Self::with). Each method returns a
/// builder in a new state that only offers the clauses that may come next,
/// so an out-of-order query does not compile. Call [`ToSQL::to_sql`] for the
/// SQL text and parameters, or `prepare()` for a statement with
/// placeholders. The drivers in the `drizzle` crate wrap this builder to run
/// the statements.
///
/// # Type parameters
///
/// - `Schema`: the schema the query runs against.
/// - `State`: which clauses have been added so far.
/// - `Table`: the table the last FROM or JOIN added, or the target table of
///   an INSERT, UPDATE or DELETE.
/// - `Marker`: the selected columns and the tables in scope.
/// - `Row`: the Rust type of one result row.
/// - `Grouped`: the GROUP BY columns.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select(users.name)
///     .from(users)
///     .r#where(eq(users.active, true))
///     .order_by(asc(users.name))
///     .limit(10);
/// assert_eq!(
///     query.to_sql().sql(),
///     "SELECT `users`.`name` FROM `users` WHERE `users`.`active` = ? ORDER BY `users`.`name` ASC LIMIT ?"
/// );
/// ```
#[derive(Debug, Clone)]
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
    pub sql: SQL<'a, MySQLValue<'a>>,
    schema: PhantomData<Schema>,
    state: PhantomData<State>,
    table: PhantomData<Table>,
    marker: PhantomData<Marker>,
    row: PhantomData<Row>,
    grouped: PhantomData<Grouped>,
}

impl<'a, Schema, State, Table, Marker, Row, Grouped> ToSQL<'a, MySQLValue<'a>>
    for QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
where
    State: ExecutableState,
{
    fn to_sql(&self) -> SQL<'a, MySQLValue<'a>> {
        self.sql.clone()
    }

    fn into_sql(self) -> SQL<'a, MySQLValue<'a>> {
        self.sql
    }
}

impl<'a, Schema, State, Table, Marker, Row, Grouped>
    QueryBuilder<'a, Schema, State, Table, Marker, Row, Grouped>
{
    pub(crate) const fn from_sql(sql: SQL<'a, MySQLValue<'a>>) -> Self {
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
    /// Creates a query builder for the schema `S`.
    #[must_use]
    pub const fn new<S>() -> QueryBuilder<'a, S, BuilderInit> {
        QueryBuilder::from_sql(SQL::empty())
    }
}

drizzle_core::builder_methods! {
    (QueryBuilder query ['a] 'a MySQLValue<'a>; MySQLSchemaType)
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
    start;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.select(users.id).from(users).comment("list-users");
    /// assert_eq!(query.to_sql().sql(), "/*list-users*/ SELECT `users`.`id` FROM `users`");
    /// ```
    comments;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// let prepared = db
    ///     .select(users.id)
    ///     .from(users)
    ///     .r#where(eq(users.name, users.name.placeholder("name")))
    ///     .prepare();
    /// assert_eq!(prepared.sql(), "SELECT `users`.`id` FROM `users` WHERE `users`.`name` = ?");
    /// ```
    prepare;
}

// Not one of the `start` methods: `MySQL` has no INSERT after WITH. The WITH
// goes on the SELECT the rows come from.
impl<'a, Schema> QueryBuilder<'a, Schema, BuilderInit> {
    /// Starts an `INSERT INTO table`. Continue with `values`, `select`,
    /// `columns` or `ignore`.
    pub fn insert<Table>(&self, table: Table) -> InsertBuilder<'a, Schema, InsertInitial, Table>
    where
        Table: SQLTable<'a, MySQLSchemaType, MySQLValue<'a>>,
    {
        QueryBuilder::from_sql(drizzle_core::helpers::insert::<_, MySQLSchemaType, _>(
            &table,
        ))
    }
}
