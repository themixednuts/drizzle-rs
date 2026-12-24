//! The relational [`QueryBuilder`]: query settings and relations, without a
//! connection.

use core::marker::PhantomData;

use crate::prelude::*;
use crate::relation::{CardWrap, RelationDef};
use crate::{PaginationArg, SQL, SQLParam};

use super::handle::RelationHandle;
use super::row::QueryRow;
use super::store::RelEntry;

// =============================================================================
// Column selection types
// =============================================================================

// =============================================================================
// Clause typestates
// =============================================================================

/// Marker: no WHERE clause has been set (default).
pub struct NoWhere;

/// Marker: a WHERE clause has been set.
pub struct HasWhere;

/// Marker: no ORDER BY clause has been set (default).
pub struct NoOrderBy;

/// Marker: an ORDER BY clause has been set.
pub struct HasOrderBy;

/// Marker: no LIMIT has been set (default).
pub struct NoLimit;

/// Marker: a LIMIT has been set (allows calling `.offset()`).
pub struct HasLimit;

/// Marker: both LIMIT and OFFSET have been set.
pub struct HasOffset;

/// Composite typestate tracking which query clauses have been set.
///
/// Each type parameter is a zero-sized marker:
/// - `W`: [`NoWhere`] (default) or [`HasWhere`]
/// - `Ord`: [`NoOrderBy`] (default) or [`HasOrderBy`]
/// - `Lim`: [`NoLimit`] (default), [`HasLimit`], or [`HasOffset`]
pub struct Clauses<W = NoWhere, Ord = NoOrderBy, Lim = NoLimit> {
    _marker: PhantomData<(W, Ord, Lim)>,
}

/// Marker: select all columns (default). The result model is `T::Select`.
pub struct AllColumns;

/// Partial column selection. The result model is `T::PartialSelect`.
pub struct PartialColumns {
    /// The subset of column names to include in the query.
    pub columns: Vec<&'static str>,
}

/// Maps a column selection mode to the appropriate select model type.
pub trait ResolveSelect<T: QueryTable> {
    /// The model type produced by this column selection.
    type Model;
}

impl<T: QueryTable> ResolveSelect<T> for AllColumns {
    type Model = T::Select;
}

impl<T: QueryTable> ResolveSelect<T> for PartialColumns {
    type Model = T::PartialSelect;
}

/// Converts a column selector into a list of column names.
pub trait IntoColumnSelection {
    /// Consumes self and returns the selected column names.
    fn into_column_names(self) -> Vec<&'static str>;
}

// =============================================================================
// QueryBuilder
// =============================================================================

/// Builder for a relational query: one table, its filters, and the
/// relations to load with it.
///
/// Drivers wrap this with a connection (`db.query(table)`) to run it.
///
/// - `Rels` holds the relation handles added with [`with`](Self::with):
///   `()` when empty, `(RelationHandle<...>, Rest)` otherwise, so the whole
///   relation tree is part of the type.
/// - `Cols` is [`AllColumns`] (default) or [`PartialColumns`].
/// - `Cl` is a [`Clauses`] value recording which of WHERE, ORDER BY,
///   LIMIT and OFFSET are set.
///
/// # Compile-time checks
///
/// Each clause can be set once; calling `.r#where(...)` twice, or
/// `.offset(...)` before `.limit(...)`, does not compile. WHERE and ORDER BY
/// may only read columns of the queried table.
pub struct QueryBuilder<'a, V: SQLParam, T, Rels = (), Cols = AllColumns, Cl = Clauses> {
    #[doc(hidden)]
    pub where_sql: SQL<'a, V>,
    #[doc(hidden)]
    pub order_by_sql: SQL<'a, V>,
    #[doc(hidden)]
    pub limit: Option<SQL<'a, V>>,
    #[doc(hidden)]
    pub offset: Option<SQL<'a, V>>,
    #[doc(hidden)]
    pub relations: Rels,
    #[doc(hidden)]
    pub cols: Cols,
    _marker: PhantomData<(T, Cl)>,
}

impl<'a, V: SQLParam, T> QueryBuilder<'a, V, T> {
    /// Creates a builder for table `T` with no clauses or relations.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            where_sql: SQL::empty(),
            order_by_sql: SQL::empty(),
            limit: None,
            offset: None,
            relations: (),
            cols: AllColumns,
            _marker: PhantomData,
        }
    }
}

impl<'a, V: SQLParam, T> Default for QueryBuilder<'a, V, T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, V: SQLParam, T, Rels, Cols, Cl> QueryBuilder<'a, V, T, Rels, Cols, Cl> {
    /// Loads the relation `handle` with each row.
    ///
    /// The relation must start from this builder's table.
    #[allow(clippy::type_complexity)]
    pub fn with<R, N, C, RCl>(
        self,
        handle: RelationHandle<'a, V, R, N, C, RCl>,
    ) -> QueryBuilder<'a, V, T, (RelationHandle<'a, V, R, N, C, RCl>, Rels), Cols, Cl>
    where
        R: RelationDef<Source = T> + 'static,
    {
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: self.order_by_sql,
            limit: self.limit,
            offset: self.offset,
            relations: (handle, self.relations),
            cols: self.cols,
            _marker: PhantomData,
        }
    }
}

/// WHERE is only available when no WHERE clause has been set yet.
impl<'a, V: SQLParam, T, Rels, Cols, Ord, Lim>
    QueryBuilder<'a, V, T, Rels, Cols, Clauses<NoWhere, Ord, Lim>>
{
    /// Sets the WHERE clause.
    ///
    /// Can only be called once; combine conditions with `and(...)` or
    /// `or(...)`. The condition must be boolean and may only read columns of
    /// the queried table.
    pub fn r#where<E, ScopeProof>(
        self,
        condition: E,
    ) -> QueryBuilder<'a, V, T, Rels, Cols, Clauses<HasWhere, Ord, Lim>>
    where
        E: crate::expr::Expr<'a, V>,
        E::Sources: crate::scope::RowSources
            + crate::scope::SourcesIn<crate::Cons<T, crate::Nil>, ScopeProof>,
        E::SQLType: crate::types::BooleanLike,
        V: 'a,
    {
        QueryBuilder {
            // A `None` condition filters nothing.
            where_sql: condition.into_condition_sql().unwrap_or_else(SQL::empty),
            order_by_sql: self.order_by_sql,
            limit: self.limit,
            offset: self.offset,
            relations: self.relations,
            cols: self.cols,
            _marker: PhantomData,
        }
    }
}

/// ORDER BY is only available when no ORDER BY clause has been set yet.
impl<'a, V: SQLParam, T, Rels, Cols, W, Lim>
    QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, NoOrderBy, Lim>>
{
    /// Sets the ORDER BY clause, such as `asc(col)` or `(desc(a), asc(b))`.
    ///
    /// Can only be called once. The expressions may only read columns of the
    /// queried table.
    pub fn order_by<E, ScopeProof>(
        self,
        expr: E,
    ) -> QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, HasOrderBy, Lim>>
    where
        E: crate::traits::ToSQL<'a, V> + crate::expr::ExprSources,
        E::Sources: crate::scope::NoAggregates
            + crate::scope::SourcesIn<crate::Cons<T, crate::Nil>, ScopeProof>,
        V: 'a,
    {
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: expr.to_sql(),
            limit: self.limit,
            offset: self.offset,
            relations: self.relations,
            cols: self.cols,
            _marker: PhantomData,
        }
    }
}

/// LIMIT is only available when no LIMIT has been set yet.
impl<'a, V: SQLParam, T, Rels, Cols, W, Ord>
    QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, Ord, NoLimit>>
{
    /// Sets the LIMIT (see [`PaginationArg`]). Can only be called once, and
    /// must come before [`offset`](QueryBuilder::offset).
    pub fn limit<P>(self, n: P) -> QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, Ord, HasLimit>>
    where
        P: PaginationArg<'a, V>,
        V: 'a,
    {
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: self.order_by_sql,
            limit: Some(n.into_pagination_sql()),
            offset: self.offset,
            relations: self.relations,
            cols: self.cols,
            _marker: PhantomData,
        }
    }
}

/// OFFSET requires LIMIT to have been set first.
impl<'a, V: SQLParam, T, Rels, Cols, W, Ord>
    QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, Ord, HasLimit>>
{
    /// Sets the OFFSET. Only available after
    /// [`limit`](QueryBuilder::limit).
    pub fn offset<P>(self, n: P) -> QueryBuilder<'a, V, T, Rels, Cols, Clauses<W, Ord, HasOffset>>
    where
        P: PaginationArg<'a, V>,
        V: 'a,
    {
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: self.order_by_sql,
            limit: self.limit,
            offset: Some(n.into_pagination_sql()),
            relations: self.relations,
            cols: self.cols,
            _marker: PhantomData,
        }
    }
}

// Column selection can only be chosen once.
impl<'a, V: SQLParam, T: QueryTable, Rels, Cl> QueryBuilder<'a, V, T, Rels, AllColumns, Cl> {
    /// Selects only the given columns.
    ///
    /// Rows decode into `T::PartialSelect`, with only these fields set.
    pub fn columns<S: IntoColumnSelection>(
        self,
        selector: S,
    ) -> QueryBuilder<'a, V, T, Rels, PartialColumns, Cl> {
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: self.order_by_sql,
            limit: self.limit,
            offset: self.offset,
            relations: self.relations,
            cols: PartialColumns {
                columns: selector.into_column_names(),
            },
            _marker: PhantomData,
        }
    }

    /// Selects every column except the given ones.
    ///
    /// Rows decode into `T::PartialSelect`, with the omitted fields unset.
    pub fn omit<S: IntoColumnSelection>(
        self,
        selector: S,
    ) -> QueryBuilder<'a, V, T, Rels, PartialColumns, Cl> {
        let omitted = selector.into_column_names();
        let columns = T::COLUMN_NAMES
            .iter()
            .copied()
            .filter(|c| !omitted.contains(c))
            .collect();
        QueryBuilder {
            where_sql: self.where_sql,
            order_by_sql: self.order_by_sql,
            limit: self.limit,
            offset: self.offset,
            relations: self.relations,
            cols: PartialColumns { columns },
            _marker: PhantomData,
        }
    }
}

// =============================================================================
// BuildStore / BuildRow
// =============================================================================

/// Maps a builder's relation list to the JSON-decode store type.
pub trait BuildStore {
    /// Storage type for the configured relations.
    type Store;
}

impl BuildStore for () {
    type Store = ();
}

impl<'a, V: SQLParam, R, Nested, Rest, Cols, Cl> BuildStore
    for (RelationHandle<'a, V, R, Nested, Cols, Cl>, Rest)
where
    R: RelationDef,
    R::Target: QueryTable,
    Cols: ResolveSelect<R::Target>,
    Nested: BuildStore,
    Rest: BuildStore,
{
    type Store = RelEntry<
        R,
        <R::Card as CardWrap>::Wrap<
            QueryRow<<Cols as ResolveSelect<R::Target>>::Model, <Nested as BuildStore>::Store>,
        >,
        <Rest as BuildStore>::Store,
    >;
}

/// Assembles a decoded relation store into the public query row type.
///
/// With no relations, `Row` is the base select / partial-select model. Each
/// `.with(...)` wraps that row in a generated `*With*` struct that exposes the
/// relation as a named field.
pub trait BuildRow<Base>: BuildStore {
    /// Row type returned by `find_many` / `find_first`.
    type Row;

    /// Builds the public row from a base model and decoded relation store.
    fn assemble(base: Base, store: Self::Store) -> Self::Row;
}

impl<Base> BuildRow<Base> for () {
    type Row = Base;

    fn assemble(base: Base, (): ()) -> Self::Row {
        base
    }
}

impl<'a, V: SQLParam, R, Nested, Rest, Cols, Cl, Base> BuildRow<Base>
    for (RelationHandle<'a, V, R, Nested, Cols, Cl>, Rest)
where
    R: RelationDef + crate::relation::AssembleRel,
    R::Target: QueryTable,
    Cols: ResolveSelect<R::Target>,
    Nested: BuildRow<<Cols as ResolveSelect<R::Target>>::Model>,
    Rest: BuildRow<Base>,
    Self: BuildStore<
        Store = RelEntry<
            R,
            <R::Card as CardWrap>::Wrap<
                QueryRow<<Cols as ResolveSelect<R::Target>>::Model, Nested::Store>,
            >,
            Rest::Store,
        >,
    >,
{
    type Row = <R as crate::relation::AssembleRel>::Row<Rest::Row, Nested::Row>;

    fn assemble(base: Base, store: Self::Store) -> Self::Row {
        let (data, rest) = store.into_parts();
        let inner = Rest::assemble(base, rest);
        let children = R::Card::map_wrap(data, |child_row| {
            let (child_base, child_store) = child_row.into_parts();
            Nested::assemble(child_base, child_store)
        });
        R::assemble_row(inner, children)
    }
}

// =============================================================================
// QueryTable
// =============================================================================

/// SQL normalization applied before a relational JSON value is decoded.
///
/// Table macros choose this from the declared SQL type. The shared renderer
/// owns the dialect syntax, while the driver-owned codec remains responsible
/// for converting the normalized JSON value into the Rust field type.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonProjectionKind {
    /// Use the SQL value as-is.
    Native,
    /// Preserve binary bytes as a tagged hexadecimal JSON object.
    TaggedHex,
    /// Cast the SQL value to text before JSON construction.
    Text,
    /// Cast the SQL value to an unsigned integer before JSON construction.
    Unsigned,
}

/// Per-column relational JSON normalization metadata.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonColumnProjection {
    /// SQL column name.
    pub column: &'static str,
    /// Normalization performed by the dialect renderer.
    pub kind: JsonProjectionKind,
}

/// Dialect-agnostic table metadata for the query API.
///
/// Provides the table name, column names, and select model types
/// without requiring dialect-specific type parameters.
pub trait QueryTable {
    /// The select model type for this table (all columns).
    type Select;
    /// The partial select model type (all fields `Option<T>`).
    type PartialSelect;
    /// The unqualified SQL table name.
    const TABLE_NAME: &'static str;
    /// The optional schema/database namespace.
    const TABLE_SCHEMA: Option<&'static str> = None;
    /// All column names in SELECT order.
    const COLUMN_NAMES: &'static [&'static str];
    /// Structured SQL table identity and all columns in SELECT order.
    ///
    /// Keeping the namespace separate from the name lets renderers quote each
    /// identifier independently instead of treating `schema.table` as one
    /// identifier. The default preserves manual implementations of the older
    /// `TABLE_NAME` and `COLUMN_NAMES` contract.
    const TABLE: crate::TableSqlRef = crate::TableSqlRef {
        schema: Self::TABLE_SCHEMA,
        name: Self::TABLE_NAME,
        column_names: Self::COLUMN_NAMES,
    };
    /// Column names that store or may store BLOB data (for example UUID bytes
    /// and columns backed by a type-owned SQLite codec).
    ///
    /// SQLite query projection carries the runtime storage class in a tagged
    /// JSON value and hex-encodes BLOB payloads. The owning codec decodes that
    /// tag, so malformed or affinity-mismatched cells fail closed.
    const BLOB_COLUMNS: &'static [&'static str] = &[];
    /// Columns requiring dialect-specific normalization before they enter a
    /// relational JSON object.
    #[doc(hidden)]
    const JSON_PROJECTIONS: &'static [JsonColumnProjection] = &[];
}

#[cfg(test)]
mod tests {
    use super::QueryTable;

    struct LegacyManualTable;

    impl QueryTable for LegacyManualTable {
        type Select = ();
        type PartialSelect = ();
        const TABLE_NAME: &'static str = "legacy";
        const COLUMN_NAMES: &'static [&'static str] = &["id"];
    }

    #[test]
    fn structured_table_identity_defaults_from_legacy_constants() {
        assert_eq!(LegacyManualTable::TABLE.schema, None);
        assert_eq!(LegacyManualTable::TABLE.name, "legacy");
        assert_eq!(LegacyManualTable::TABLE.column_names, ["id"]);
    }
}
