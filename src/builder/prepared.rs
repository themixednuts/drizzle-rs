//! The prepared statement every driver shares.
//!
//! A driver names it with its own `Driver` type and adds `execute`, `all` and
//! `get` for that name.

use core::marker::PhantomData;

use drizzle_core::{
    SQL, SQLParam, ToSQL,
    param::{Param, ParamBind},
};
use smallvec::SmallVec;
use std::borrow::Cow;

/// A driver that runs prepared statements.
#[doc(hidden)]
pub trait PreparedDriver {
    /// What the driver keeps with each statement between runs.
    type Cache: Clone + Default;
}

/// A dialect value stored in a prepared statement, which can lend or copy the
/// data it borrows.
#[doc(hidden)]
pub trait StoredValue: SQLParam {
    /// The same value type, borrowing for `'b`.
    type At<'b>: SQLParam;

    /// Lends this value for one run of the statement.
    fn lend(&self) -> Self::At<'_>;

    /// Copies the borrowed data.
    fn detach(self) -> Self::At<'static>;
}

#[cfg(feature = "sqlite")]
impl StoredValue for drizzle_sqlite::values::SQLiteValue<'_> {
    type At<'b> = drizzle_sqlite::values::SQLiteValue<'b>;

    fn lend(&self) -> Self::At<'_> {
        self.as_ref().into_value()
    }

    fn detach(self) -> Self::At<'static> {
        drizzle_sqlite::values::OwnedSQLiteValue::from(self).into()
    }
}

#[cfg(feature = "postgres")]
impl StoredValue for drizzle_postgres::values::PostgresValue<'_> {
    type At<'b> = drizzle_postgres::values::PostgresValue<'b>;

    fn lend(&self) -> Self::At<'_> {
        self.clone()
    }

    fn detach(self) -> Self::At<'static> {
        drizzle_postgres::values::OwnedPostgresValue::from(self).into()
    }
}

#[cfg(feature = "mysql")]
impl StoredValue for drizzle_mysql::values::MySQLValue<'_> {
    type At<'b> = drizzle_mysql::values::MySQLValue<'b>;

    fn lend(&self) -> Self::At<'_> {
        self.clone()
    }

    fn detach(self) -> Self::At<'static> {
        drizzle_mysql::values::OwnedMySQLValue::from(self).into()
    }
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

    /// Returns the rendered SQL, with the dialect's placeholders.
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
    pub fn into_owned(
        self,
    ) -> PreparedStatement<'static, V::At<'static>, Driver, Marker, DecodedRow, Grouped>
    where
        V: StoredValue,
    {
        let params = self.inner.params.into_vec().into_iter().map(|param| {
            Param::new(
                param.placeholder,
                param
                    .value
                    .map(|value| Cow::Owned(value.into_owned().detach())),
            )
        });
        PreparedStatement {
            inner: drizzle_core::prepared::PreparedStatement {
                text_segments: self.inner.text_segments,
                params: params.collect(),
                sql: self.inner.sql,
            },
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
        V: StoredValue,
    {
        self.inner.bind_with(params, V::lend)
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
