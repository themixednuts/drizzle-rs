//! Index hints: `USE INDEX`, `FORCE INDEX` and `IGNORE INDEX`.
//!
//! A SELECT's FROM table takes a hint through the
//! [`use_index`](crate::builder::SelectBuilder::use_index) family of builder
//! methods, a joined table through [`MySQLIndexHintExt`].

use crate::{common::MySQLSchemaType, traits::MySQLTable, values::MySQLValue};
use core::marker::PhantomData;
use drizzle_core::join::{JoinArg, JoinSource, foreign_key_condition};
use drizzle_core::{Join, SQL, SQLIndex, SQLIndexInfo, SQLTableInfo, ToSQL, Token};

mod index_hint_private {
    pub trait Kind {}
    pub trait List<'a, Table> {}
}

/// The type-level marker of a `USE INDEX` hint.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct UseIndex;

/// The type-level marker of a `FORCE INDEX` hint.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ForceIndex;

/// The type-level marker of a `IGNORE INDEX` hint.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct IgnoreIndex;

impl index_hint_private::Kind for UseIndex {}
impl index_hint_private::Kind for ForceIndex {}
impl index_hint_private::Kind for IgnoreIndex {}

#[doc(hidden)]
pub trait IndexHintKind: index_hint_private::Kind {
    const SQL: &'static str;
}

impl IndexHintKind for UseIndex {
    const SQL: &'static str = "USE INDEX ";
}

impl IndexHintKind for ForceIndex {
    const SQL: &'static str = "FORCE INDEX ";
}

impl IndexHintKind for IgnoreIndex {
    const SQL: &'static str = "IGNORE INDEX ";
}

/// One index of `Table`, or a tuple of up to eight.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a list of `{Table}` indexes",
    label = "an index hint names one or more indexes of the hinted table",
    note = "pass one generated index of `{Table}`, or a tuple of them"
)]
#[doc(hidden)]
pub trait IndexHintList<'a, Table>: index_hint_private::List<'a, Table> {
    fn names(&self) -> SQL<'a, MySQLValue<'a>>;
}

impl<'a, Table, Index> index_hint_private::List<'a, Table> for Index where
    Index: SQLIndex<'a, MySQLSchemaType, MySQLValue<'a>, Table = Table>
{
}

impl<'a, Table, Index> IndexHintList<'a, Table> for Index
where
    Index: SQLIndex<'a, MySQLSchemaType, MySQLValue<'a>, Table = Table>,
{
    fn names(&self) -> SQL<'a, MySQLValue<'a>> {
        SQL::ident(SQLIndexInfo::name(self))
    }
}

macro_rules! index_hint_tuple {
    ($($index:ident: $field:tt),+) => {
        impl<'a, Table, $($index),+> index_hint_private::List<'a, Table> for ($($index,)+)
        where
            $($index: SQLIndex<'a, MySQLSchemaType, MySQLValue<'a>, Table = Table>,)+
        {
        }

        impl<'a, Table, $($index),+> IndexHintList<'a, Table> for ($($index,)+)
        where
            $($index: SQLIndex<'a, MySQLSchemaType, MySQLValue<'a>, Table = Table>,)+
        {
            fn names(&self) -> SQL<'a, MySQLValue<'a>> {
                SQL::join(
                    [$(SQL::ident(SQLIndexInfo::name(&self.$field)),)+],
                    Token::COMMA,
                )
            }
        }
    };
}

index_hint_tuple!(A: 0, B: 1);
index_hint_tuple!(A: 0, B: 1, C: 2);
index_hint_tuple!(A: 0, B: 1, C: 2, D: 3);
index_hint_tuple!(A: 0, B: 1, C: 2, D: 3, E: 4);
index_hint_tuple!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5);
index_hint_tuple!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6);
index_hint_tuple!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7);

/// A table with one index hint, ready to be joined.
///
/// Created by the methods of [`MySQLIndexHintExt`].
#[derive(Debug, Clone, Copy)]
pub struct IndexHintedTable<Table, Indexes, Kind> {
    table: Table,
    indexes: Indexes,
    kind: PhantomData<Kind>,
}

impl<Table, Indexes, Kind> IndexHintedTable<Table, Indexes, Kind> {
    fn into_sql<'a>(self) -> SQL<'a, MySQLValue<'a>>
    where
        Table: MySQLTable<'a>,
        Indexes: IndexHintList<'a, Table>,
        Kind: IndexHintKind,
    {
        self.table
            .into_sql()
            .append(SQL::raw(Kind::SQL))
            .append(self.indexes.names().parens())
    }
}

impl<'a, Table, Indexes, Kind> JoinSource<'a, MySQLValue<'a>>
    for IndexHintedTable<Table, Indexes, Kind>
where
    Table: MySQLTable<'a>,
    Indexes: IndexHintList<'a, Table>,
    Kind: IndexHintKind,
{
    type JoinedTable = Table;

    fn into_join_source_sql(self) -> SQL<'a, MySQLValue<'a>> {
        self.into_sql()
    }
}

/// Adds an index hint to a table you are about to join.
///
/// Implemented for every `MySQL` table. For the FROM table, use the
/// `use_index` / `force_index` / `ignore_index` methods on the select
/// builder instead. Each index must belong to the hinted table; an index of
/// another table does not compile. Pass one index or a tuple of up to eight.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("doctest_setup.txt")]
/// use drizzle::core::expr::eq;
///
/// let query = db
///     .select((users.id, posts.id))
///     .from(users)
///     .inner_join((posts.use_index(PostsUserIdIdx::new()), eq(posts.user_id, users.id)));
/// assert_eq!(
///     query.to_sql().sql(),
///     "SELECT `users`.`id`, `posts`.`id` FROM `users` INNER JOIN `posts` USE INDEX (`posts_user_id_idx`) ON `posts`.`user_id` = `users`.`id`"
/// );
/// ```
pub trait MySQLIndexHintExt: Sized {
    /// Adds `USE INDEX (..)`: `MySQL` only considers these indexes.
    fn use_index<Indexes>(self, indexes: Indexes) -> IndexHintedTable<Self, Indexes, UseIndex>
    where
        Indexes: for<'a> IndexHintList<'a, Self>,
    {
        IndexHintedTable {
            table: self,
            indexes,
            kind: PhantomData,
        }
    }

    /// Adds `FORCE INDEX (..)`: `MySQL` uses a table scan only if none of
    /// these indexes can be used.
    fn force_index<Indexes>(self, indexes: Indexes) -> IndexHintedTable<Self, Indexes, ForceIndex>
    where
        Indexes: for<'a> IndexHintList<'a, Self>,
    {
        IndexHintedTable {
            table: self,
            indexes,
            kind: PhantomData,
        }
    }

    /// Adds `IGNORE INDEX (..)`: `MySQL` does not use these indexes.
    fn ignore_index<Indexes>(self, indexes: Indexes) -> IndexHintedTable<Self, Indexes, IgnoreIndex>
    where
        Indexes: for<'a> IndexHintList<'a, Self>,
    {
        IndexHintedTable {
            table: self,
            indexes,
            kind: PhantomData,
        }
    }
}

impl<Table> MySQLIndexHintExt for Table where Table: for<'a> MySQLTable<'a> {}

pub(crate) fn index_hint<'a, Table, Indexes, Kind>(indexes: &Indexes) -> SQL<'a, MySQLValue<'a>>
where
    Table: MySQLTable<'a>,
    Indexes: IndexHintList<'a, Table>,
    Kind: IndexHintKind,
{
    SQL::raw(Kind::SQL).append(indexes.names().parens())
}

impl<'a, Joined, Indexes, Kind, From, Via> JoinArg<'a, MySQLValue<'a>, From, Via>
    for IndexHintedTable<Joined, Indexes, Kind>
where
    Joined: MySQLTable<'a> + drizzle_core::JoinKey<From, Via>,
    From: SQLTableInfo + Default,
    Indexes: IndexHintList<'a, Joined>,
    Kind: IndexHintKind,
{
    type JoinedTable = Joined;
    type OnSources = ();

    fn into_join_sql(self, join: Join) -> SQL<'a, MySQLValue<'a>> {
        let condition = foreign_key_condition(&self.table);
        join.into_sql()
            .append(self.into_sql())
            .push(Token::ON)
            .append(condition)
    }
}
