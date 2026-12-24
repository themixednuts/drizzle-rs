//! The relational query builder (`db.query(table)`), shared by every driver.
//!
//! A driver supplies a [`QueryRowFormat`] for its connection, a
//! [`PositionalRow`] impl for its row type, and the `run` module its other
//! queries go through ([`crate::builder::run`]). [`relational_finders!`] then
//! writes a runner's `find_many` and `find_first`.

use core::marker::PhantomData;

use drizzle_core::error::{DrizzleError, Result};
use drizzle_core::expr::{Expr, ExprSources};
use drizzle_core::prepared::PreparedStatement;
use drizzle_core::query::{
    AllColumns, BuildRow, Clauses, DeserializeStore, FromJsonObject, HasLimit, HasOffset,
    HasOrderBy, HasWhere, IntoColumnSelection, NoLimit, NoOrderBy, NoWhere, PartialColumns,
    QueryBuilder, QueryTable, RelationHandle, RenderRelations, ResolveSelect,
};
use drizzle_core::scope::SourcesIn;
use drizzle_core::{Cons, Nil, PaginationArg, SQL, SQLParam, ToSQL};

/// How a driver encodes the root row's base columns when a query selects every
/// column.
///
/// Most rows carry each base column as its own result column (`false`). The
/// Workers runtime (Cloudflare D1, Durable Objects) passes integers as
/// JavaScript numbers, exact only up to 2^53, so there the base columns travel
/// as one JSON `"__base"` column (`true`).
pub trait QueryRowFormat {
    /// Whether base columns are wrapped in one JSON `"__base"` column.
    const WRAP_BASE_JSON: bool = false;
}

/// Maps a relational query runner to the detached prepared-query driver marker.
///
/// Each driver implements it for its database handle and its transaction
/// references, so a query prepared inside a transaction produces the same
/// prepared query, with the same SQL shape and executors, as one prepared on
/// the database handle.
pub trait RelationalPreparedDriver {
    /// Connection type the prepared query will execute against.
    type PreparedDriver: QueryRowFormat;
}

/// The root columns a relational query loads: [`AllColumns`] or
/// [`PartialColumns`].
pub trait RootColumns<T: QueryTable>: ResolveSelect<T> {
    /// Whether the base columns travel as one JSON column on every driver.
    const WRAP_BASE_JSON: bool;

    fn names(&self) -> &[&'static str];
}

impl<T: QueryTable> RootColumns<T> for AllColumns {
    const WRAP_BASE_JSON: bool = false;

    fn names(&self) -> &[&'static str] {
        T::COLUMN_NAMES
    }
}

impl<T: QueryTable> RootColumns<T> for PartialColumns {
    const WRAP_BASE_JSON: bool = true;

    fn names(&self) -> &[&'static str] {
        &self.columns
    }
}

/// A driver row that reads JSON text by result column index.
pub trait PositionalRow {
    fn json(&self, index: usize) -> Result<Option<String>>;
}

/// A [`PositionalRow`] that `Select*` models convert from with
/// `TryFrom<&Row>`.
pub trait TryIntoSelect: PositionalRow {}

/// Decodes one result row into the root model and its relations.
pub trait DecodeRow<T: QueryTable, Row>: RootColumns<T> {
    /// # Errors
    ///
    /// Returns an error when a column or relation does not decode.
    fn decode<Rels>(row: Row) -> Result<Loaded<T, Rels, Self>>
    where
        Rels: BuildRow<Self::Model>,
        Rels::Store: DeserializeStore;
}

impl<'r, T, Row> DecodeRow<T, &'r Row> for AllColumns
where
    T: QueryTable,
    T::Select: TryFrom<&'r Row, Error: Into<DrizzleError>>,
    Row: TryIntoSelect,
{
    fn decode<Rels>(row: &'r Row) -> Result<Loaded<T, Rels, Self>>
    where
        Rels: BuildRow<T::Select>,
        Rels::Store: DeserializeStore,
    {
        let base = T::Select::try_from(row).map_err(Into::into)?;
        assemble::<Rels, _, _>(base, row, T::COLUMN_NAMES.len())
    }
}

impl<'r, T, Row> DecodeRow<T, &'r Row> for PartialColumns
where
    T: QueryTable,
    T::PartialSelect: FromJsonObject,
    Row: PositionalRow,
{
    fn decode<Rels>(row: &'r Row) -> Result<Loaded<T, Rels, Self>>
    where
        Rels: BuildRow<T::PartialSelect>,
        Rels::Store: DeserializeStore,
    {
        assemble::<Rels, _, _>(json_base(row)?, row, 1)
    }
}

/// Workers rows, whose root model is always JSON: a number above 2^53 is only
/// exact as text.
#[cfg(all(any(feature = "d1", feature = "durable"), target_arch = "wasm32"))]
impl<'r, T> DecodeRow<T, &'r drizzle_sqlite::row::SQLiteRow> for AllColumns
where
    T: QueryTable,
    T::Select: FromJsonObject,
{
    fn decode<Rels>(row: &'r drizzle_sqlite::row::SQLiteRow) -> Result<Loaded<T, Rels, Self>>
    where
        Rels: BuildRow<T::Select>,
        Rels::Store: DeserializeStore,
    {
        assemble::<Rels, _, _>(json_base(row)?, row, 1)
    }
}

#[cfg(all(any(feature = "d1", feature = "durable"), target_arch = "wasm32"))]
impl PositionalRow for drizzle_sqlite::row::SQLiteRow {
    fn json(&self, index: usize) -> Result<Option<String>> {
        self.get(index)
    }
}

/// Reads the root model from the JSON `"__base"` object, which is column 0.
fn json_base<Base: FromJsonObject>(row: &impl PositionalRow) -> Result<Base> {
    let base = row.json(0)?.ok_or_else(|| {
        DrizzleError::ConversionError("relational query returned no \"__base\" object".into())
    })?;
    Base::from_json_str(&base, "base")
}

/// Adds the relations, one JSON column each from `first_relation` on, to the
/// root model.
pub(crate) fn assemble<Rels, Base, Row>(
    base: Base,
    row: &Row,
    first_relation: usize,
) -> Result<Rels::Row>
where
    Rels: BuildRow<Base>,
    Rels::Store: DeserializeStore,
    Row: PositionalRow,
{
    let mut columns = first_relation..;
    let store = Rels::Store::from_json_columns(&mut || {
        columns.next().map_or(Ok(None), |index| row.json(index))
    })?;
    Ok(Rels::assemble(base, store))
}

/// The row a relational query returns: the root model with its relations.
pub type Loaded<T, Rels, Cols> = <Rels as BuildRow<<Cols as ResolveSelect<T>>::Model>>::Row;

/// Renders a relational query in the row format `Runner`'s driver reads.
pub(crate) fn render<'a, Runner, V, T, Rels, Cols, Cl>(
    builder: QueryBuilder<'a, V, T, Rels, Cols, Cl>,
) -> SQL<'a, V>
where
    Runner: RelationalPreparedDriver,
    V: SQLParam,
    T: QueryTable,
    Rels: RenderRelations<'a, V>,
    Cols: RootColumns<T>,
{
    let mut relations = Vec::new();
    builder.relations.render_into(&mut relations);
    drizzle_core::query::build_query_sql(
        T::TABLE,
        builder.cols.names(),
        T::BLOB_COLUMNS,
        T::JSON_PROJECTIONS,
        relations,
        builder.where_sql,
        builder.order_by_sql,
        builder.limit,
        builder.offset,
        Cols::WRAP_BASE_JSON || Runner::PreparedDriver::WRAP_BASE_JSON,
    )
}

/// A relational query (`db.query(table)`), which loads rows together with
/// their related rows in one SQL statement.
///
/// Add relations with [`with`](Self::with), narrow it with
/// [`r#where`](Self::r#where), [`order_by`](Self::order_by),
/// [`limit`](Self::limit), and [`offset`](Self::offset), then run it with
/// the driver's `find_many()` or `find_first()`. Each clause can be set once.
#[must_use = "a query builder does nothing until it runs (`.execute()`, `.all()`, `.get()`, ...)"]
pub struct DrizzleQueryBuilder<
    'db,
    'a,
    V: SQLParam,
    Runner,
    Schema,
    T,
    Rels = (),
    Cols = AllColumns,
    Cl = Clauses,
> {
    pub(crate) runner: Runner,
    pub(crate) builder: QueryBuilder<'a, V, T, Rels, Cols, Cl>,
    schema: PhantomData<(&'db (), Schema)>,
}

/// A relational query rendered once, made by
/// [`DrizzleQueryBuilder::prepare`].
///
/// It is detached from the connection: the driver's `find_many` and
/// `find_first` take the connection and the placeholder bindings on each call.
#[derive(Debug, Clone)]
pub struct DrizzlePreparedQuery<'a, V: SQLParam, Driver, T, Rels, Cols> {
    pub(crate) inner: PreparedStatement<'a, V>,
    marker: PhantomData<(Driver, T, Rels, Cols)>,
}

impl<V: SQLParam, Driver, T, Rels, Cols> DrizzlePreparedQuery<'_, V, Driver, T, Rels, Cols> {
    /// Returns the rendered SQL, with the dialect's placeholders.
    #[must_use]
    pub fn sql(&self) -> &str {
        self.inner.sql()
    }

    /// Returns how many placeholder bindings each run expects.
    #[must_use]
    pub fn param_count(&self) -> usize {
        self.inner.external_param_count()
    }
}

impl<V: SQLParam, Driver, T, Rels, Cols> core::fmt::Display
    for DrizzlePreparedQuery<'_, V, Driver, T, Rels, Cols>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.sql())
    }
}

impl<'db, 'a, V: SQLParam, Runner, Schema, T: QueryTable>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T>
{
    /// Starts a relational query on `runner`.
    #[allow(dead_code)] // unused when only a dialect without a driver is enabled
    pub(crate) const fn new(runner: Runner) -> Self {
        Self {
            runner,
            builder: QueryBuilder::new(),
            schema: PhantomData,
        }
    }
}

impl<'db, 'a, V: SQLParam, Runner, Schema, T, Rels, Cols, Cl>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Cl>
{
    fn map<Rels2, Cols2, Cl2>(
        self,
        f: impl FnOnce(
            QueryBuilder<'a, V, T, Rels, Cols, Cl>,
        ) -> QueryBuilder<'a, V, T, Rels2, Cols2, Cl2>,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels2, Cols2, Cl2> {
        DrizzleQueryBuilder {
            runner: self.runner,
            builder: f(self.builder),
            schema: PhantomData,
        }
    }

    /// Loads a relation with each row, such as `users.posts()`.
    ///
    /// Relation handles can nest their own `.with(..)` and clauses. Call `with`
    /// again to load more relations.
    #[allow(clippy::type_complexity)]
    pub fn with<R, N, C, RCl>(
        self,
        handle: RelationHandle<'a, V, R, N, C, RCl>,
    ) -> DrizzleQueryBuilder<
        'db,
        'a,
        V,
        Runner,
        Schema,
        T,
        (RelationHandle<'a, V, R, N, C, RCl>, Rels),
        Cols,
        Cl,
    >
    where
        R: drizzle_core::relation::RelationDef<Source = T> + 'static,
    {
        self.map(|builder| builder.with(handle))
    }

    /// Renders this relational query once into a reusable
    /// [`DrizzlePreparedQuery`].
    ///
    /// Put column placeholders in the clauses, then run it with the driver's
    /// prepared `find_many`/`find_first`, binding each placeholder by name.
    pub fn prepare(self) -> DrizzlePreparedQuery<'a, V, Runner::PreparedDriver, T, Rels, Cols>
    where
        Runner: RelationalPreparedDriver,
        T: QueryTable,
        Rels: RenderRelations<'a, V>,
        Cols: RootColumns<T>,
    {
        let query = render::<Runner, _, _, _, _, _>(self.builder);
        DrizzlePreparedQuery {
            inner: drizzle_core::prepared::prepare_render(&query),
            marker: PhantomData,
        }
    }
}

/// WHERE is only available when no WHERE clause has been set yet.
impl<'db, 'a, V: SQLParam, Runner, Schema, T, Rels, Cols, Ord, Lim>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<NoWhere, Ord, Lim>>
{
    /// Filters the root rows. Combine conditions with a tuple (`AND`), `and`,
    /// or `or`; this can be called once.
    ///
    /// The condition may only read the queried table's columns.
    #[allow(clippy::type_complexity)]
    pub fn r#where<E, ScopeProof>(
        self,
        condition: E,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<HasWhere, Ord, Lim>>
    where
        V: 'a,
        E: ExprSources + Expr<'a, V>,
        E::Sources: SourcesIn<Cons<T, Nil>, ScopeProof>,
        E::SQLType: drizzle_core::types::BooleanLike,
    {
        self.map(|builder| builder.r#where(condition))
    }
}

/// ORDER BY is only available when no ORDER BY clause has been set yet.
impl<'db, 'a, V: SQLParam, Runner, Schema, T, Rels, Cols, W, Lim>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, NoOrderBy, Lim>>
{
    /// Orders the root rows. This can be called once; pass a tuple to order by
    /// several columns.
    #[allow(clippy::type_complexity)]
    pub fn order_by<E, ScopeProof>(
        self,
        expr: E,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, HasOrderBy, Lim>>
    where
        E: ExprSources + ToSQL<'a, V>,
        E::Sources: SourcesIn<Cons<T, Nil>, ScopeProof>,
    {
        self.map(|builder| builder.order_by(expr))
    }
}

/// LIMIT is only available when no LIMIT has been set yet.
impl<'db, 'a, V: SQLParam, Runner, Schema, T, Rels, Cols, W, Ord>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, Ord, NoLimit>>
{
    /// Returns at most `n` root rows. This can be called once.
    #[allow(clippy::type_complexity)]
    pub fn limit<P>(
        self,
        n: P,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, Ord, HasLimit>>
    where
        P: PaginationArg<'a, V>,
    {
        self.map(|builder| builder.limit(n))
    }
}

/// OFFSET requires LIMIT to have been set first.
impl<'db, 'a, V: SQLParam, Runner, Schema, T, Rels, Cols, W, Ord>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, Ord, HasLimit>>
{
    /// Skips the first `n` root rows. Call [`limit`](Self::limit) first.
    #[allow(clippy::type_complexity)]
    pub fn offset<P>(
        self,
        n: P,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, Cols, Clauses<W, Ord, HasOffset>>
    where
        P: PaginationArg<'a, V>,
    {
        self.map(|builder| builder.offset(n))
    }
}

impl<'db, 'a, V: SQLParam, Runner, Schema, T: QueryTable, Rels, Cl>
    DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, AllColumns, Cl>
{
    /// Loads only the listed columns.
    ///
    /// Rows then use the table's `PartialSelect*` model, where every field is an
    /// `Option` and unselected ones are `None`.
    #[allow(clippy::type_complexity)]
    pub fn columns<S: IntoColumnSelection>(
        self,
        selector: S,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, PartialColumns, Cl> {
        self.map(|builder| builder.columns(selector))
    }

    /// Loads every column except the listed ones.
    ///
    /// Rows then use the table's `PartialSelect*` model, where every field is an
    /// `Option` and omitted ones are `None`.
    #[allow(clippy::type_complexity)]
    pub fn omit<S: IntoColumnSelection>(
        self,
        selector: S,
    ) -> DrizzleQueryBuilder<'db, 'a, V, Runner, Schema, T, Rels, PartialColumns, Cl> {
        self.map(|builder| builder.omit(selector))
    }
}

/// Implements `find_many` and `find_first` for one runner type.
///
/// `for<'r> $row` is the row the runner's `load_relational(query, decode)`
/// passes to `decode`. Start with `async` for async drivers.
#[allow(unused_macros)]
macro_rules! relational_finders {
    (@impl [$($async:ident)?] [$($await:tt)*]
     $(#[$meta:meta])* impl[$($generics:tt)*] $value:ty, $runner:ty, for<$r:lifetime> $row:ty $(, where[$($bound:tt)*])?) => {
        $(#[$meta])*
        impl<'db, 'q, $($generics)*, T, Rels, Cols, Cl>
            $crate::builder::relational::DrizzleQueryBuilder<
                'db, 'q, $value, $runner, Schema, T, Rels, Cols, Cl,
            >
        $(where $($bound)*)?
        {
            /// Runs the relational query and returns every root row with its
            /// loaded relations, in the table's `Select*` shape, or
            /// `PartialSelect*` after `.columns(..)` or `.omit(..)`.
            ///
            /// # Errors
            ///
            /// Returns an error when the query fails or a row cannot be decoded.
            pub $($async)? fn find_many(
                self,
            ) -> drizzle_core::error::Result<
                Vec<$crate::builder::relational::Loaded<T, Rels, Cols>>,
            >
            where
                T: drizzle_core::query::QueryTable,
                Cols: for<$r> $crate::builder::relational::DecodeRow<T, $row>,
                Rels: drizzle_core::query::BuildRow<
                        <Cols as drizzle_core::query::ResolveSelect<T>>::Model,
                    > + drizzle_core::query::RenderRelations<'q, $value>,
                Rels::Store: drizzle_core::query::DeserializeStore,
            {
                let query = $crate::builder::relational::render::<$runner, _, _, _, _, _>(
                    self.builder,
                );
                run::all(self.runner, &query, |row| Cols::decode::<Rels>(row))$($await)*
            }
        }

        $(#[$meta])*
        impl<'db, 'q, $($generics)*, T, Rels, Cols, W, Ord>
            $crate::builder::relational::DrizzleQueryBuilder<
                'db, 'q, $value, $runner, Schema, T, Rels, Cols,
                drizzle_core::query::Clauses<W, Ord, drizzle_core::query::NoLimit>,
            >
        $(where $($bound)*)?
        {
            /// Runs the relational query with `LIMIT 1` and returns the first
            /// root row, or `None` when nothing matches.
            ///
            /// Available only while no `.limit(..)` is set.
            ///
            /// # Errors
            ///
            /// Returns an error when the query fails or the row cannot be
            /// decoded.
            pub $($async)? fn find_first(
                self,
            ) -> drizzle_core::error::Result<
                Option<$crate::builder::relational::Loaded<T, Rels, Cols>>,
            >
            where
                T: drizzle_core::query::QueryTable,
                Cols: for<$r> $crate::builder::relational::DecodeRow<T, $row>,
                Rels: drizzle_core::query::BuildRow<
                        <Cols as drizzle_core::query::ResolveSelect<T>>::Model,
                    > + drizzle_core::query::RenderRelations<'q, $value>,
                Rels::Store: drizzle_core::query::DeserializeStore,
            {
                Ok(self.limit(1).find_many()$($await)*?.into_iter().next())
            }
        }
    };
    ($(#[$meta:meta])* async $($rest:tt)*) => {
        $crate::builder::relational::relational_finders!(
            @impl [async] [.await] $(#[$meta])* $($rest)*
        );
    };
    ($($rest:tt)*) => {
        $crate::builder::relational::relational_finders!(@impl [] [] $($rest)*);
    };
}
#[allow(unused_imports)]
pub(crate) use relational_finders;
