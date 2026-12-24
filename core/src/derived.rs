//! Typed derived-table projections.
//!
//! A [`Derived`] value is a complete SELECT used as a named source
//! (`(SELECT ...) AS "name"`) in another query's FROM or JOIN. It exposes
//! only the columns the SELECT returns, as typed [`DerivedField`]s. Dialect
//! builders create one with `.alias(name)` after checking the query is
//! complete.

use core::marker::PhantomData;

use crate::cte::CTEView;
use crate::expr::{AllScalar, Expr, ExprSources, HasAggStatus, Null, Nullability, Scalar};
use crate::row::{
    ExprValueType, GroupByIdentity, GroupedBy, HasSelectModel, IntoGroupBy, IntoSelectTarget,
    ListToTuple, Scoped, SelectCols, SelectStar, SelectedExpressionList,
};
use crate::scope::{OuterQuery, SourcesIn};
use crate::{
    Concat, Cons, Nil, SQL, SQLColumnInfo, SQLParam, SQLSchemaType, SQLTable, Tag, ToSQL, Token,
};

mod private {
    pub trait Projection {}
    pub trait Selection {}
    pub trait Output {}

    impl<Marker, Scope, Used> Selection for crate::Scoped<Marker, Scope, Used> {}
}

/// A complete SELECT used as a named source in another query:
/// `(SELECT ...) AS "name"`.
///
/// Create one with a SELECT builder's `.alias(name)`, where `name` is a
/// [`Tag`] value. Read its columns through [`fields`](Self::fields). Columns
/// of a derived table resolve against its alias, so the scope check treats
/// it like an aliased table.
pub struct Derived<'a, V: SQLParam, Name, Projection, Query> {
    query: Query,
    marker: PhantomData<(&'a (), V, Name, Projection)>,
}

impl<'a, V, Name, Projection, Query> Derived<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    /// Creates a derived source without checking its query.
    ///
    /// # Safety
    ///
    /// `query` must select exactly the columns described by `Projection`, in
    /// the same order, and must already satisfy the dialect builder's
    /// aggregate rules. Its scope is checked where the derived source is
    /// used, through `Query`'s [`ExprSources`].
    #[doc(hidden)]
    #[track_caller]
    pub unsafe fn new_unchecked(query: Query) -> Self {
        Projection::validate();
        Self {
            query,
            marker: PhantomData,
        }
    }

    /// Returns the underlying query.
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// Returns the typed columns of this source, each rendered as
    /// `"name"."column"`.
    pub fn fields(&self) -> Projection::Fields
    where
        Name: Tag,
        Projection: DerivedProjection<Name>,
    {
        Projection::fields()
    }
}

impl<'a, V: SQLParam, Name, Projection, Query: Clone> Clone
    for Derived<'a, V, Name, Projection, Query>
{
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            marker: PhantomData,
        }
    }
}

impl<'a, V, Name, Projection, Query> ToSQL<'a, V> for Derived<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Query: ToSQL<'a, V>,
{
    fn to_sql(&self) -> SQL<'a, V> {
        self.query
            .to_sql()
            .parens()
            .push(Token::AS)
            .append(SQL::table(crate::TableRef::sql(Name::NAME, &[])))
    }

    fn into_sql(self) -> SQL<'a, V> {
        self.query
            .into_sql()
            .parens()
            .push(Token::AS)
            .append(SQL::table(crate::TableRef::sql(Name::NAME, &[])))
    }
}

// A derived source is looked up in scope by its alias name.
impl<V: SQLParam, Name, Projection, Query: ExprSources> crate::scope::ScopeEntry
    for Derived<'_, V, Name, Projection, Query>
{
    type Key = crate::scope::AliasKey<Name>;
    type Nullable = crate::expr::NonNull;
    type Sources = Query::Sources;
}

impl<V, Name, Projection, Query> crate::scope::SourceColumns
    for Derived<'_, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type Columns = Projection::Columns;
    type Owner = Projection::Owner;
}

impl<'a, V, Name, Projection, Query> HasSelectModel for Derived<'a, V, Name, Projection, Query>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type SelectModel = Projection::Row;

    const COLUMN_COUNT: usize = Projection::COLUMN_COUNT;
}

/// Maps a SELECT projection to the fields and row exposed by a derived source.
#[doc(hidden)]
pub trait DerivedProjection<Name: Tag>: private::Projection {
    /// The typed columns returned by [`Derived::fields`].
    type Fields;
    /// The typed columns as a `Cons` list.
    type Columns;
    /// The type the columns are [`ColumnOf`](crate::traits::ColumnOf).
    type Owner;
    /// The row type of `SELECT *` from the derived source.
    type Row;

    /// Number of columns.
    const COLUMN_COUNT: usize;

    /// Checks the projection at construction time.
    ///
    /// # Panics
    ///
    /// Implementations panic when two columns share an output name.
    fn validate() {}

    /// Builds the typed columns.
    fn fields() -> Self::Fields;
}

/// Select markers whose query can become a derived source or a CTE.
///
/// `Proof` is a witness type the compiler infers.
///
/// The `SELECT *` implementations deliberately match only an exact one-source
/// scope. After a join, `SELECT *` contains more columns and cannot soundly
/// expose the last joined table as its complete projection.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this selection cannot become a derived table or a CTE",
    label = "its columns do not have distinct names and types",
    note = "select a column or a tuple of columns; `select(())` works for a query of one table",
    note = "name computed expressions with `.named::<Tag>()`"
)]
pub trait DerivedSelection<'a, V: SQLParam, Schema, Table, Proof>: private::Selection {
    type Projection;
}

impl<'a, V, Schema, Table, Used> DerivedSelection<'a, V, Schema, Table, ()>
    for Scoped<SelectStar, Cons<Table, Nil>, Used>
where
    V: SQLParam + 'a,
    Schema: SQLSchemaType,
    Table: SQLTable<'a, Schema, V>,
{
    type Projection = TableProjection<'a, V, Schema, Table>;
}

impl<'a, V, Schema, Name, Projection, Query, Used>
    DerivedSelection<'a, V, Schema, Derived<'a, V, Name, Projection, Query>, ()>
    for Scoped<SelectStar, Cons<Derived<'a, V, Name, Projection, Query>, Nil>, Used>
where
    V: SQLParam,
{
    type Projection = Projection;
}

impl<'a, V, Schema, Name, Projection, Query, Used>
    DerivedSelection<'a, V, Schema, &CTEView<'a, V, Name, Projection, Query>, ()>
    for Scoped<SelectStar, Cons<&CTEView<'a, V, Name, Projection, Query>, Nil>, Used>
where
    V: SQLParam,
    Name: Tag,
    Projection: DerivedProjection<Name>,
{
    type Projection = Projection;
}

impl<'a, V, Schema, Table, Columns, Scope, Used, Proof>
    DerivedSelection<'a, V, Schema, Table, Proof> for Scoped<SelectCols<Columns>, Scope, Used>
where
    V: SQLParam,
    Columns: SelectedExpressionList,
    Scope: Concat<OuterQuery>,
    Columns::Expressions: OutputsIn<Scope::Output, Proof>,
    <Columns::Expressions as OutputsIn<Scope::Output, Proof>>::Outputs: ListToTuple,
{
    type Projection = SelectCols<
        <<Columns::Expressions as OutputsIn<Scope::Output, Proof>>::Outputs as ListToTuple>::Tuple,
    >;
}

/// The output columns of a SELECT list evaluated in `Scope`: each expression,
/// or [`OuterJoinOutput`] of it when an outer join can make it NULL.
#[doc(hidden)]
pub trait OutputsIn<Scope, Proof> {
    type Outputs: crate::TypeSet;
}

impl<Scope> OutputsIn<Scope, ()> for Nil {
    type Outputs = Self;
}

impl<Head, Tail, Scope, HeadProof, TailProof> OutputsIn<Scope, (HeadProof, TailProof)>
    for Cons<Head, Tail>
where
    Head: ExprSources,
    Head::Sources: SourcesIn<Scope, HeadProof>,
    Tail: OutputsIn<Scope, TailProof>,
{
    type Outputs = Cons<
        <<Head::Sources as SourcesIn<Scope, HeadProof>>::Nullable as Nullability>::Pick<
            Head,
            OuterJoinOutput<Head>,
        >,
        Tail::Outputs,
    >;
}

/// An output column of a derived table that an outer join inside it can leave
/// NULL. It is the expression `E`, always nullable.
#[doc(hidden)]
pub struct OuterJoinOutput<E>(PhantomData<E>);

impl<'a, V, E> ToSQL<'a, V> for OuterJoinOutput<E>
where
    V: SQLParam,
    E: ProjectionOutput,
{
    fn to_sql(&self) -> SQL<'a, V> {
        SQL::ident(E::output_name())
    }
}

impl<'a, V, E> Expr<'a, V> for OuterJoinOutput<E>
where
    V: SQLParam + 'a,
    E: ProjectionOutput + Expr<'a, V>,
{
    type SQLType = E::SQLType;
    type Nullable = Null;
    type Aggregate = Scalar;
}

impl<E: ExprValueType> ExprValueType for OuterJoinOutput<E> {
    type ValueType = E::OrNull;
    type OrNull = E::OrNull;
}

impl<E: ExprSources> ExprSources for OuterJoinOutput<E> {
    type Sources = E::Sources;
}

impl<E> HasAggStatus for OuterJoinOutput<E> {
    type Status = AllScalar;
}

impl<E: ProjectionOutput> private::Output for OuterJoinOutput<E> {}

impl<E: ProjectionOutput> ProjectionOutput for OuterJoinOutput<E> {
    fn output_name() -> &'static str {
        E::output_name()
    }
}

/// Projection marker used when a dialect has proven that `SELECT *` comes from
/// one base table.
#[doc(hidden)]
pub struct TableProjection<'a, V: SQLParam, Schema, Table>(PhantomData<(&'a (), V, Schema, Table)>);

impl<V: SQLParam, Schema, Table> private::Projection for TableProjection<'_, V, Schema, Table> {}

impl<'a, V, Schema, Name, Table> DerivedProjection<Name> for TableProjection<'a, V, Schema, Table>
where
    V: SQLParam + 'a,
    Schema: SQLSchemaType,
    Name: Tag + 'static,
    Table: SQLTable<'a, Schema, V> + HasSelectModel,
    Table::Aliased<Name>:
        HasSelectModel<SelectModel = Table::SelectModel> + crate::scope::SourceColumns,
{
    type Fields = Table::Aliased<Name>;
    type Columns = <Table::Aliased<Name> as crate::scope::SourceColumns>::Columns;
    type Owner = Table::Aliased<Name>;
    type Row = Table::SelectModel;

    const COLUMN_COUNT: usize = Table::COLUMN_COUNT;

    fn fields() -> Self::Fields {
        Table::alias::<Name>()
    }
}

/// Owns the columns of the derived table or CTE named `Name`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DerivedColumns<Name>(PhantomData<Name>);

/// A column of a derived source named `Name`, rendered as
/// `"name"."output"`.
///
/// `Output` is the selected expression (a column or a named expression),
/// which supplies the output name, SQL type and nullability.
pub struct DerivedField<Name, Output>(PhantomData<(Name, Output)>);

impl<Name, Output> Copy for DerivedField<Name, Output> {}

impl<Name, Output> Clone for DerivedField<Name, Output> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Name, Output> Default for DerivedField<Name, Output> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<'a, V, Name, Output> ToSQL<'a, V> for DerivedField<Name, Output>
where
    V: SQLParam,
    Name: Tag,
    Output: ProjectionOutput,
{
    fn to_sql(&self) -> SQL<'a, V> {
        SQL::ident(Name::NAME)
            .push(Token::DOT)
            .append(SQL::ident(Output::output_name()))
    }
}

impl<'a, V, Name, Output> Expr<'a, V> for DerivedField<Name, Output>
where
    V: SQLParam + 'a,
    Name: Tag,
    Output: ProjectionOutput + Expr<'a, V>,
{
    type SQLType = Output::SQLType;
    type Nullable = Output::Nullable;
    type Aggregate = Scalar;
}

impl<Name, Output> ExprValueType for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput + ExprValueType,
{
    type ValueType = Output::ValueType;
    type OrNull = Output::OrNull;
}

impl<Name, Output> IntoSelectTarget for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput + ExprValueType,
{
    type Marker = SelectCols<(Self,)>;
}

impl<Name, Output> HasAggStatus for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput,
{
    type Status = AllScalar;
}

impl<Name, Output> GroupByIdentity for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput,
{
    type Identity = Self;
}

impl<Name, Output> crate::traits::ColumnOf<DerivedColumns<Name>> for DerivedField<Name, Output> {}

// A derived field reads the derived source named `Name`.
impl<Name, Output> ExprSources for DerivedField<Name, Output> {
    type Sources = crate::scope::Src<crate::scope::AliasKey<Name>, Self>;
}

impl<'a, V, Name, Output> IntoGroupBy<'a, V> for DerivedField<Name, Output>
where
    V: SQLParam + 'a,
    Name: Tag,
    Output: ProjectionOutput,
{
    type Grouped = GroupedBy<Nil, Cons<Self, Nil>>;
}

/// Supplies the static output name for one SELECT expression.
#[doc(hidden)]
pub trait ProjectionOutput: private::Output {
    /// The column's name in the derived table.
    fn output_name() -> &'static str;
}

impl<Column> private::Output for Column where Column: SQLColumnInfo + Default {}

impl<Column> ProjectionOutput for Column
where
    Column: SQLColumnInfo + Default,
{
    fn output_name() -> &'static str {
        Column::default().name()
    }
}

impl<E, Name> ProjectionOutput for crate::expr::NamedExpr<E, Name>
where
    Name: Tag,
{
    fn output_name() -> &'static str {
        Name::NAME
    }
}

impl<E, Name> private::Output for crate::expr::NamedExpr<E, Name> where Name: Tag {}

impl<Name, Output> ProjectionOutput for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput,
{
    fn output_name() -> &'static str {
        Output::output_name()
    }
}

impl<Name, Output> private::Output for DerivedField<Name, Output>
where
    Name: Tag,
    Output: ProjectionOutput,
{
}

macro_rules! impl_derived_projection_tuple {
    ($($output:ident),+; $($_index:tt),+) => {
        impl<Name, $($output),+> DerivedProjection<Name> for SelectCols<($($output,)+)>
        where
            Name: Tag,
            $($output: ProjectionOutput + ExprValueType,)+
        {
            type Fields = ($(DerivedField<Name, $output>,)+);
            type Columns = impl_derived_projection_tuple!(@cons Name $($output),+);
            type Owner = DerivedColumns<Name>;
            type Row = ($(<$output as ExprValueType>::ValueType,)+);

            const COLUMN_COUNT: usize = impl_derived_projection_tuple!(@count $($output),+);

            fn validate() {
                let names = [$(<$output as ProjectionOutput>::output_name(),)+];
                let mut left = 0;
                while left < names.len() {
                    let mut right = left + 1;
                    while right < names.len() {
                        assert!(
                            names[left] != names[right],
                            "derived projection contains duplicate output name `{}`; name one expression with `.named::<Tag>()`",
                            names[left],
                        );
                        right += 1;
                    }
                    left += 1;
                }
            }

            fn fields() -> Self::Fields {
                ($(DerivedField::<Name, $output>::default(),)+)
            }
        }

        impl<$($output),+> private::Projection for SelectCols<($($output,)+)>
        where
            $($output: ProjectionOutput + ExprValueType,)+
        {
        }
    };
    (@cons $name:ident $head:ident) => { Cons<DerivedField<$name, $head>, Nil> };
    (@cons $name:ident $head:ident, $($tail:ident),+) => {
        Cons<DerivedField<$name, $head>, impl_derived_projection_tuple!(@cons $name $($tail),+)>
    };
    (@count $head:ident $(,$tail:ident)*) => {
        1usize $(+ { let _ = stringify!($tail); 1usize })*
    };
}

with_col_sizes!(impl_derived_projection_tuple);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dialect, SQLiteDialect};

    #[derive(Clone, Debug)]
    struct TestParam;

    impl SQLParam for TestParam {
        const DIALECT: Dialect = Dialect::SQLite;
        type DialectMarker = SQLiteDialect;
    }

    struct Alias;

    impl Tag for Alias {
        const NAME: &'static str = "alias";
    }

    struct First;
    struct Second;

    impl private::Output for First {}
    impl private::Output for Second {}

    impl ProjectionOutput for First {
        fn output_name() -> &'static str {
            "duplicate"
        }
    }

    impl ProjectionOutput for Second {
        fn output_name() -> &'static str {
            "duplicate"
        }
    }

    impl ExprValueType for First {
        type ValueType = i32;
        type OrNull = Option<i32>;
    }

    impl ExprValueType for Second {
        type ValueType = i32;
        type OrNull = Option<i32>;
    }

    #[test]
    #[should_panic(expected = "duplicate output name")]
    fn duplicate_projection_names_are_rejected() {
        let _: Derived<'_, TestParam, Alias, SelectCols<(First, Second)>, ()> =
            // SAFETY: This test exercises projection-name validation before
            // the query is ever rendered or decoded.
            unsafe { Derived::new_unchecked(()) };
    }
}
