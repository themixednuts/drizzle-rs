//! Driver-neutral common table expression types.

use core::{marker::PhantomData, ops::Deref};

use crate::derived::DerivedName;
use crate::derived::DerivedProjection;
use crate::expr::NonNull;
use crate::row::HasSelectModel;
use crate::scope::{AliasKey, ScopeEntry, SourceColumns};
use crate::{SQL, SQLParam, Tag, ToSQL, Token};

/// Something that can be listed in a `WITH` clause.
pub trait CTEDefinition<'a, V: SQLParam> {
    /// Renders the definition: `"name" AS (SELECT ...)`.
    fn cte_definition(&self) -> SQL<'a, V>;
}

/// A named common table expression: a SELECT that other queries can read like
/// a table.
///
/// Create one with a SELECT builder's `.into_cte(name)`, where `name` is a
/// [`Tag`] value. Pass it to `.with(...)` to define it, then use a reference to
/// it as a source; there it renders as its quoted name.
///
/// It has the columns the SELECT returns as typed [`fields`](Self::fields),
/// and derefs to them.
pub struct CTEView<'a, V: SQLParam, Name: Tag, Projection: DerivedProjection<Name>, Query> {
    fields: Projection::Fields,
    query: Query,
    marker: PhantomData<(&'a (), V, Name)>,
}

impl<'a, V, Name, Projection, Query> CTEView<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    /// Creates a CTE without checking its query.
    ///
    /// # Safety
    ///
    /// `query` must be a complete SELECT that returns exactly the columns
    /// described by `Projection`, in the same order, and must already satisfy
    /// the dialect builder's scope and aggregate rules.
    #[doc(hidden)]
    #[track_caller]
    pub unsafe fn new_unchecked(query: Query) -> Self {
        Projection::validate();
        Self {
            fields: Projection::fields(),
            query,
            marker: PhantomData,
        }
    }

    /// Returns the defining query.
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// Returns the typed columns, each rendered as `"name"."column"`.
    pub fn fields(&self) -> Projection::Fields {
        Projection::fields()
    }
}

impl<V, Name, Projection, Query: Clone> Clone for CTEView<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    fn clone(&self) -> Self {
        Self {
            fields: Projection::fields(),
            query: self.query.clone(),
            marker: PhantomData,
        }
    }
}

impl<'a, V, Name, Projection, Query> CTEDefinition<'a, V>
    for CTEView<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
    Query: ToSQL<'a, V>,
{
    fn cte_definition(&self) -> SQL<'a, V> {
        SQL::ident(Name::NAME)
            .push(Token::AS)
            .append(self.query.to_sql().parens())
    }
}

impl<'a, V: SQLParam, CTE: CTEDefinition<'a, V>> CTEDefinition<'a, V> for &CTE {
    fn cte_definition(&self) -> SQL<'a, V> {
        (*self).cte_definition()
    }
}

// A CTE is looked up in scope by its name, like an aliased table.
impl<V, Name, Projection, Query> ScopeEntry for CTEView<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type Key = AliasKey<DerivedName<Name>>;
    type Nullable = NonNull;
    // The CTE's query is checked where it is defined.
    type Sources = ();
}

impl<V, Name, Projection, Query> SourceColumns for CTEView<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type Columns = Projection::Columns;
    type Owner = Projection::Owner;
}

impl<V, Name, Projection, Query> HasSelectModel for CTEView<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type SelectModel = Projection::Row;

    const COLUMN_COUNT: usize = Projection::COLUMN_COUNT;
}

impl<V, Name, Projection, Query> Deref for CTEView<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type Target = Projection::Fields;

    fn deref(&self) -> &Self::Target {
        &self.fields
    }
}

impl<'a, V, Name, Projection, Query> ToSQL<'a, V> for CTEView<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    fn to_sql(&self) -> SQL<'a, V> {
        SQL::table(const { &crate::TableRef::sql(Name::NAME, &[]) })
    }
}
