//! The prepared statement every driver shares.
//!
//! A driver names it with its own `Driver` type and adds `execute`, `all` and
//! `get` for that name.

use core::marker::PhantomData;

use drizzle_core::{BorrowedParam, SQL, SQLParam, ToSQL, dialect::ParamStyle, param::ParamBind};
use smallvec::SmallVec;

/// A driver that runs prepared statements.
#[doc(hidden)]
pub trait PreparedDriver {
    /// What the driver keeps with each statement between runs.
    type Cache: Clone + Default;

    /// How the driver's statements write placeholders.
    const PARAM_STYLE: ParamStyle;
}

/// A database handle or transaction whose queries can be prepared.
///
/// A statement prepared inside a transaction has the same type as one prepared
/// on the handle.
#[doc(hidden)]
pub trait Prepares {
    /// The driver that runs the prepared statements.
    type PreparedDriver: PreparedDriver;
}

/// The query's compile-time types. A statement holds no value of them, so it is
/// `Send` and `Sync` whatever they are.
type Markers<Marker, DecodedRow, Grouped> = PhantomData<fn() -> (Marker, DecodedRow, Grouped)>;

/// A query rendered once, ready to run many times with new placeholder values.
///
/// Made by `.prepare()` on a query builder; each driver module names it for
/// that driver and adds `execute`, `all` and `get`.
///
/// It borrows the values embedded in the query for `'a`. Call
/// [`into_owned`](Self::into_owned) to get a `PreparedStatement<'static, ..>`
/// that can be stored anywhere.
///
/// `Marker`, `DecodedRow` and `Grouped` carry the query's selection, inferred
/// row type and `GROUP BY` columns, so `all` and `get` make the same
/// compile-time checks as the query builder.
pub struct PreparedStatement<
    'a,
    V: SQLParam,
    Driver: PreparedDriver,
    Marker = (),
    DecodedRow = (),
    Grouped = (),
> {
    inner: drizzle_core::prepared::PreparedStatement<'a, V>,
    pub(crate) cache: Driver::Cache,
    marker: Markers<Marker, DecodedRow, Grouped>,
}

impl<'a, V: SQLParam, Driver: PreparedDriver, Marker, DecodedRow, Grouped>
    PreparedStatement<'a, V, Driver, Marker, DecodedRow, Grouped>
{
    pub(crate) fn new(inner: drizzle_core::prepared::PreparedStatement<'a, V>) -> Self {
        Self {
            inner,
            cache: Driver::Cache::default(),
            marker: PhantomData,
        }
    }

    /// Returns the rendered SQL, with the placeholders the driver sends.
    #[must_use]
    pub fn sql(&self) -> &str {
        self.inner.sql()
    }

    /// Returns how many bindings each run expects.
    ///
    /// A placeholder name used several times counts once; values embedded in
    /// the query do not count.
    #[must_use]
    pub fn param_count(&self) -> usize {
        self.inner.external_param_count()
    }

    /// Copies the embedded values, so the statement no longer borrows them.
    #[must_use]
    pub fn into_owned<'b>(
        self,
    ) -> PreparedStatement<'b, V::At<'b>, Driver, Marker, DecodedRow, Grouped>
    where
        V: BorrowedParam,
    {
        PreparedStatement {
            inner: self.inner.into_owned(),
            cache: self.cache,
            marker: PhantomData,
        }
    }

    /// Matches `params` to the placeholders and returns the SQL with every
    /// value to send, in order.
    ///
    /// `params` borrow for this run only, not for as long as the statement.
    #[inline]
    pub(crate) fn bind<'b>(
        &'b self,
        params: impl IntoIterator<Item = ParamBind<'b, V::At<'b>>>,
    ) -> drizzle_core::error::Result<(&'b str, SmallVec<[V::At<'b>; 8]>)>
    where
        V: BorrowedParam,
    {
        self.inner.bind(params)
    }
}

impl<V: SQLParam, Driver: PreparedDriver, Marker, DecodedRow, Grouped> Clone
    for PreparedStatement<'_, V, Driver, Marker, DecodedRow, Grouped>
{
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            cache: self.cache.clone(),
            marker: PhantomData,
        }
    }
}

impl<V: SQLParam, Driver: PreparedDriver, Marker, DecodedRow, Grouped> core::fmt::Debug
    for PreparedStatement<'_, V, Driver, Marker, DecodedRow, Grouped>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PreparedStatement")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl<V: SQLParam, Driver: PreparedDriver, Marker, DecodedRow, Grouped> core::fmt::Display
    for PreparedStatement<'_, V, Driver, Marker, DecodedRow, Grouped>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.sql())
    }
}

impl<'a, V: SQLParam, Driver: PreparedDriver, Marker, DecodedRow, Grouped> ToSQL<'a, V>
    for PreparedStatement<'a, V, Driver, Marker, DecodedRow, Grouped>
{
    fn to_sql(&self) -> SQL<'a, V> {
        self.inner.to_sql()
    }
}
