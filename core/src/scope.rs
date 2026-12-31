//! Compile-time checks that a query only reads tables it has joined.
//!
//! This module is internal machinery. Users never name these types; they see
//! the result as a compile error when a query reads a table it never added
//! with `.from(...)` or `.join(...)`:
//!
//! ```text
//! error[E0277]: `Posts` is not in this query's FROM/JOIN scope
//!    |
//! 47 |     db.select(users.id).from(users).r#where(eq(posts.views, 1)).all();
//!    |                                                                  ^^^ this expression reads a table that the query never joins
//! ```
//!
//! The error points at the terminal method (`.all()`, `.get()`, `.rows()`),
//! because that is where the whole query is checked.
//!
//! # How it works
//!
//! - **Scope.** A SELECT builder carries its FROM/JOIN sources in its marker
//!   type ([`Scoped`]) as a type-level list, newest first:
//!   `Cons<Posts, Cons<Users, Nil>>`. Each element is a [`ScopeEntry`].
//! - **Sources.** Every expression carries the sources it reads as a type
//!   (its [`Sources`](crate::expr::ExprSources::Sources)): `users.id` reads
//!   `Src<Users>`, and `eq(users.id, posts.author_id)` reads both.
//! - **Recording.** Each clause (JOIN ON, WHERE, GROUP BY, HAVING, ORDER BY)
//!   adds its expression's sources to the marker ([`HasScope::With`]), paired
//!   with the scope at that point ([`At`]). Joins update the scope through
//!   [`JoinStep`].
//! - **Checking.** The terminal method requires
//!   [`MarkerScopeValidFor`](crate::row::MarkerScopeValidFor), which asks
//!   [`SourcesIn`]: is every recorded source in the scope?
//!
//! The same walk also works out nullability. A source on the nullable side
//! of an outer join behaves like a table whose columns are all nullable, so
//! after `.left_join(posts)` a selected `posts.title` must be decoded as
//! `Option<String>`.
//!
//! # Sources tree
//!
//! | Node | Meaning | NULL when |
//! |------|---------|-----------|
//! | `()` | reads no source | never (from outer joins) |
//! | [`Src<T>`] | a column of source `T` | `T` is outer-joined |
//! | [`AnyColumn<T>`] | a column of source `T`, not recorded which | `T` is outer-joined |
//! | `(A, B)` | both, NULL-propagating | `A` or `B` is NULL |
//! | [`Coalesce<A, B>`] | both, NULL-absorbing | `A` and `B` are NULL |
//! | [`NonNull`] / [`Null`] | an operand's declared nullability | `Null` |
//! | [`At<Scope, S>`] | sources of another query or an earlier clause | never |
//! | `Checked<C>` | a [`QueryCheck`] of a query inside this one | never |
//! | [`Aggregated<S>`] | what an aggregate reads | `S` is NULL |
//! | [`Windowed<S>`] | what a window function reads | `S` is NULL |
//!
//! Operators whose result is never NULL (`IS NULL`, `COUNT`, `EXISTS`) wrap
//! their operands in [`ScopeOnly`], so the operands are still scope-checked
//! but cannot make the result NULL.
//!
//! # Examples
//!
//! A source in scope passes the check:
//!
//! ```
//! use drizzle_core::{Cons, Nil};
//! use drizzle_core::expr::NonNull;
//! use drizzle_core::scope::{ScopeEntry, SourcesIn, Src, TableKey, name::{H1, H2}};
//!
//! struct Users;
//! impl ScopeEntry for Users {
//!     type Key = TableKey<Cons<H1, Nil>, Users>;
//!     type Nullable = NonNull;
//!     type Sources = ();
//! }
//!
//! fn in_scope<S: SourcesIn<Scope, P>, Scope, P>() {}
//!
//! in_scope::<Src<Users>, Cons<Users, Nil>, _>();
//! ```
//!
//! A source that was never joined does not:
//!
//! ```compile_fail
//! use drizzle_core::{Cons, Nil};
//! use drizzle_core::expr::NonNull;
//! use drizzle_core::scope::{ScopeEntry, SourcesIn, Src, TableKey, name::{H1, H2}};
//!
//! struct Users;
//! struct Posts;
//! impl ScopeEntry for Users {
//!     type Key = TableKey<Cons<H1, Nil>, Users>;
//!     type Nullable = NonNull;
//!     type Sources = ();
//! }
//! impl ScopeEntry for Posts {
//!     type Key = TableKey<Cons<H2, Nil>, Posts>;
//!     type Nullable = NonNull;
//!     type Sources = ();
//! }
//!
//! fn in_scope<S: SourcesIn<Scope, P>, Scope, P>() {}
//!
//! // error: `Posts` is not in this query's FROM/JOIN scope
//! in_scope::<Src<Posts>, Cons<Users, Nil>, _>();
//! ```

use core::marker::PhantomData;

use crate::expr::{Agg, AggregateKind, NonNull, Null, Nullability, Scalar};
use crate::{Cons, DrizzleTable, Nil, SQLTableInfo};

// Bound-free `Clone`/`Copy`/`Default`/`Debug` for type-level markers, so user
// tag and table types need not implement them.
macro_rules! marker_impls {
    ($($name:ident<$($p:ident),+>),+ $(,)?) => {$(
        impl<$($p),+> Clone for $name<$($p),+> {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl<$($p),+> Copy for $name<$($p),+> {}
        impl<$($p),+> Default for $name<$($p),+> {
            fn default() -> Self {
                Self(PhantomData)
            }
        }
        impl<$($p),+> core::fmt::Debug for $name<$($p),+> {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(stringify!($name))
            }
        }
    )+};
}

marker_impls!(
    AliasKey<Tag>,
    OuterJoined<T>,
    ScopeThere<Prev>,
    TableKey<Name, Table>,
    Scoped<Marker, Scope, Used>,
    Src<T, Column>,
    AnyColumn<T>,
    Coalesce<A, B>,
    Aggregated<S>,
    Windowed<S>,
    At<Scope, S>,
    Lateral<Kind>,
);

// =============================================================================
// Scope entries
// =============================================================================

/// Something that can be listed in FROM or JOIN: a table, view, alias,
/// derived table, CTE, or raw SQL.
///
/// Table, view, and alias macros implement this for you. A column's
/// [`Sources`](crate::expr::ExprSources::Sources) names its source as
/// [`Src<T>`], and the scope check looks up `T::Key` in the query's scope.
///
/// Tables and views are keyed by their SQL name ([`TableKey`]). Aliased
/// sources (`Table::alias::<Tag>()`, derived tables, CTEs) are keyed by
/// [`AliasKey<Tag>`], because SQL resolves their columns by alias name.
pub trait ScopeEntry {
    /// How columns refer to this source: a [`TableKey`] or an [`AliasKey`].
    type Key;
    /// [`Null`] when an outer join can leave this source NULL.
    type Nullable: Nullability;
    /// Sources this source reads itself, such as the tables a derived
    /// table's subquery reads from an outer query. They resolve against the
    /// enclosing query (or, for a `LATERAL` join, the sources joined before
    /// it). Tables and views read nothing (`()`).
    type Sources;
}

impl<T: ScopeEntry + ?Sized> ScopeEntry for &T {
    type Key = T::Key;
    type Nullable = T::Nullable;
    type Sources = T::Sources;
}

/// Key of a raw SQL source (`.from(sql)`). No typed column can refer to it.
#[derive(Debug, Clone, Copy, Default)]
pub struct RawSource;

impl<V: crate::SQLParam> ScopeEntry for crate::SQL<'_, V> {
    type Key = RawSource;
    type Nullable = NonNull;
    type Sources = ();
}

/// The columns of a FROM/JOIN source, which `SELECT *` returns.
///
/// The table macros implement this for tables, views and their aliases.
pub trait SourceColumns {
    /// The columns as a `Cons` list. Empty for raw SQL, whose columns are not
    /// known.
    type Columns;
    /// The type the columns are [`ColumnOf`](crate::traits::ColumnOf): the
    /// table itself, unless the source is a named query.
    type Owner;
}

impl<T: SourceColumns + ?Sized> SourceColumns for &T {
    type Columns = T::Columns;
    type Owner = T::Owner;
}

impl<V: crate::SQLParam> SourceColumns for crate::SQL<'_, V> {
    type Columns = Nil;
    type Owner = Self;
}

impl<T: SourceColumns> SourceColumns for OuterJoined<T> {
    type Columns = T::Columns;
    type Owner = T::Owner;
}

/// The column declared by the field whose name hashes to `FIELD`.
///
/// Generated by the table macros, so that a `FromRow` derive, which sees only
/// `Users::name`, can name the column's type.
#[doc(hidden)]
pub trait NamedColumn<const FIELD: u64> {
    type Column;
}

impl<T: NamedColumn<FIELD> + ?Sized, const FIELD: u64> NamedColumn<FIELD> for &T {
    type Column = T::Column;
}

/// Key of a source that SQL refers to by an alias name. `Tag` is the alias's
/// type-level name.
pub struct AliasKey<Tag>(PhantomData<Tag>);

impl<Tag> ScopeEntry for AliasKey<Tag> {
    type Key = Self;
    type Nullable = NonNull;
    type Sources = ();
}

// Column types derive these for an alias as for the table itself.
impl<Tag> PartialEq for AliasKey<Tag> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl<Tag> Eq for AliasKey<Tag> {}
impl<Tag> PartialOrd for AliasKey<Tag> {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<Tag> Ord for AliasKey<Tag> {
    fn cmp(&self, _: &Self) -> core::cmp::Ordering {
        core::cmp::Ordering::Equal
    }
}
impl<Tag> core::hash::Hash for AliasKey<Tag> {
    fn hash<H: core::hash::Hasher>(&self, _: &mut H) {}
}

/// What the columns of `Table` are read from: the table itself, which is `()`,
/// or an [`AliasKey`]. Each generated column type takes one as its parameter.
#[doc(hidden)]
pub trait ColumnSource<Table>: Copy + Default + 'static {
    /// The source in the query's scope.
    type Source: ScopeEntry;
    /// The list of the sources whose row a primary key column tells: the
    /// source, unless it is a derived table, where a key can repeat.
    type Keyed;
    /// The table or alias name that qualifies the column.
    const NAME: &'static str;

    /// The table that declares the column.
    fn table() -> &'static dyn SQLTableInfo;
}

impl<Table: DrizzleTable + ScopeEntry> ColumnSource<Table> for () {
    type Source = Table;
    type Keyed = Cons<Table, Nil>;
    const NAME: &'static str = Table::NAME;

    fn table() -> &'static dyn SQLTableInfo {
        const { &Table::TABLE_REF }
    }
}

impl<Table: DrizzleTable, Name: crate::Tag> ColumnSource<Table> for AliasKey<Name> {
    type Source = Self;
    type Keyed = Name::Keyed<Self>;
    const NAME: &'static str = Name::NAME;

    fn table() -> &'static dyn SQLTableInfo {
        const { &Table::TABLE_REF }
    }
}

/// Scope entry for a source on the nullable side of an outer join.
///
/// `LEFT JOIN` wraps the joined source, `RIGHT JOIN` wraps every source
/// already in scope, and `FULL JOIN` wraps both.
pub struct OuterJoined<T>(PhantomData<T>);

impl<T: ScopeEntry> ScopeEntry for OuterJoined<T> {
    type Key = T::Key;
    type Nullable = Null;
    // Recorded when the source was joined.
    type Sources = ();
}

/// Proof that an item is the first element of a type-level list.
///
/// The compiler infers these proof types; users never write them.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScopeHere;

/// Proof that an item is further down a type-level list, at the position
/// `Prev` proves for the tail.
pub struct ScopeThere<Prev>(PhantomData<Prev>);

/// Proof that a table or view was found in a scope by name comparison.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScopeFound;

/// The scope `Self` contains a source whose key is `Key`.
///
/// Tables and views are looked up by SQL name, so the first (innermost)
/// matching source wins: a correlated subquery that reads the same table as
/// its outer query resolves to its own copy, as in SQL. Aliased sources are
/// looked up by alias type.
///
/// When this fails, the compiler reports "`X` is not in this query's
/// FROM/JOIN scope". `Witness` is a proof type the compiler infers.
#[diagnostic::on_unimplemented(
    message = "`{Key}` is not in this query's FROM/JOIN scope",
    label = "this expression reads a source that the query never joins",
    note = "add the source with .from(...) or a .join(...) before using its columns"
)]
pub trait ScopeContains<Key, Witness> {
    /// [`Null`] when the found source is on the nullable side of an outer join.
    type Nullable: Nullability;
}

impl<Name, Table, Scope> ScopeContains<TableKey<Name, Table>, ScopeFound> for Scope
where
    Scope: FindTable<Table>,
{
    type Nullable = Scope::Nullable;
}

impl<Tag, Head, Tail> ScopeContains<AliasKey<Tag>, ScopeHere> for Cons<Head, Tail>
where
    Head: ScopeEntry<Key = AliasKey<Tag>>,
{
    type Nullable = Head::Nullable;
}

impl<Tag, Head, Tail, Witness> ScopeContains<AliasKey<Tag>, ScopeThere<Witness>>
    for Cons<Head, Tail>
where
    Tail: ScopeContains<AliasKey<Tag>, Witness>,
{
    type Nullable = Tail::Nullable;
}

// =============================================================================
// Table keys: decidable comparison by SQL name
// =============================================================================

/// Key of a table or view: its SQL name as a type-level list of nibbles (see
/// [`name`]), plus the Rust type for error messages.
///
/// Rust's trait system cannot tell that two different types are *not*
/// equal, but it can compare two nibble lists digit by digit. Comparing by
/// name is what lets the lookup skip non-matching tables.
pub struct TableKey<Name, Table>(PhantomData<(Name, Table)>);

/// Type-level boolean `true`.
#[derive(Debug, Clone, Copy, Default)]
pub struct True;
/// Type-level boolean `false`.
#[derive(Debug, Clone, Copy, Default)]
pub struct False;

/// Type-level hex digits, by which the names of sources compare: 32 bits of a
/// hash of the name, such as `Cons<H7, Cons<H0, Cons<H6, Cons<HF, ...>>>>`.
///
/// The compiler limits how deep types may nest, so the digits do not spell
/// the name. Should two names of one query have the same hash, a check can
/// miss a mistake; the SQL is the same either way.
///
/// The table macros and [`tag!`](crate::tag) generate these lists; users never
/// write them.
pub mod name {
    use super::{False, True};

    macro_rules! nibbles {
        ($($n:ident),+) => {
            $(
                #[doc(hidden)]
                #[derive(Debug, Clone, Copy, Default)]
                pub struct $n;
            )+
        };
    }

    nibbles!(
        H0, H1, H2, H3, H4, H5, H6, H7, H8, H9, HA, HB, HC, HD, HE, HF
    );

    /// Type-level equality of two nibbles: `Out` is [`True`] or [`False`].
    pub trait NibEq<Other> {
        type Out;
    }

    macro_rules! nib_eq {
        () => {};
        ($head:ident $(, $rest:ident)*) => {
            impl NibEq<$head> for $head {
                type Out = True;
            }
            $(
                impl NibEq<$rest> for $head {
                    type Out = False;
                }
                impl NibEq<$head> for $rest {
                    type Out = False;
                }
            )*
            nib_eq!($($rest),*);
        };
    }

    nib_eq!(
        H0, H1, H2, H3, H4, H5, H6, H7, H8, H9, HA, HB, HC, HD, HE, HF
    );

    /// The type of the hex digit `N`.
    pub struct Digit<const N: u8>;

    /// The type that a [`Digit`] stands for.
    pub trait IsNibble {
        type Nibble;
    }

    macro_rules! digits {
        ($($value:literal => $nibble:ident),+ $(,)?) => {$(
            impl IsNibble for Digit<$value> {
                type Nibble = $nibble;
            }
        )+};
    }

    digits!(
        0 => H0, 1 => H1, 2 => H2, 3 => H3, 4 => H4, 5 => H5, 6 => H6, 7 => H7,
        8 => H8, 9 => H9, 10 => HA, 11 => HB, 12 => HC, 13 => HD, 14 => HE, 15 => HF,
    );

    /// The hex digit at `index` of the 64-bit FNV-1a hash of `name`.
    #[must_use]
    pub const fn digit_of(name: &str, index: u32) -> u8 {
        let bytes = name.as_bytes();
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut position = 0;
        while position < bytes.len() {
            hash = (hash ^ bytes[position] as u64).wrapping_mul(0x0100_0000_01b3);
            position += 1;
        }
        ((hash >> (index * 4)) & 0x0f) as u8
    }
}

/// The type-level digits of the name of a [`Tag`](crate::Tag).
///
/// The table macros compute those of a table themselves. The two are never
/// compared: an alias hides a table of its name.
#[doc(hidden)]
#[macro_export]
macro_rules! name_digits {
    ($name:expr) => {
        $crate::name_digits!(@list $name; 0 1 2 3 4 5 6 7)
    };
    (@list $name:expr;) => { $crate::Nil };
    (@list $name:expr; $index:literal $($rest:literal)*) => {
        $crate::Cons<
            <$crate::scope::name::Digit<{ $crate::scope::name::digit_of($name, $index) }>
                as $crate::scope::name::IsNibble>::Nibble,
            $crate::name_digits!(@list $name; $($rest)*)
        >
    };
}

/// Type-level equality of two nibble lists: `Out` is [`True`] or [`False`].
#[doc(hidden)]
pub trait NameEq<Other> {
    type Out;
}

impl NameEq<Nil> for Nil {
    type Out = True;
}

impl<H, T> NameEq<Cons<H, T>> for Nil {
    type Out = False;
}

impl<H, T> NameEq<Nil> for Cons<H, T> {
    type Out = False;
}

impl<HA, TA, HB, TB> NameEq<Cons<HB, TB>> for Cons<HA, TA>
where
    HA: name::NibEq<HB>,
    HA::Out: NameEqRest<TA, TB>,
{
    type Out = <HA::Out as NameEqRest<TA, TB>>::Out;
}

/// Compares the rest of two names only while the prefixes match.
#[doc(hidden)]
pub trait NameEqRest<A, B> {
    type Out;
}

impl<A: NameEq<B>, B> NameEqRest<A, B> for True {
    type Out = A::Out;
}

impl<A, B> NameEqRest<A, B> for False {
    type Out = False;
}

/// Whether `Self` and `Key` are the keys of the same source: `Out` is [`True`]
/// or [`False`].
#[doc(hidden)]
pub trait IsKey<Key> {
    type Out;
}

impl<Name, Table, Other, OtherTable> IsKey<TableKey<Other, OtherTable>> for TableKey<Name, Table>
where
    Name: NameEq<Other>,
{
    type Out = Name::Out;
}

impl<Name, Other> IsKey<AliasKey<Other>> for AliasKey<Name>
where
    Name: crate::Tag<Digits: NameEq<Other::Digits>>,
    Other: crate::Tag,
{
    type Out = <Name::Digits as NameEq<Other::Digits>>::Out;
}

// A table under an alias is not read by the table's name, nor the other way
// round.
impl<Name, Table, Other> IsKey<AliasKey<Other>> for TableKey<Name, Table> {
    type Out = False;
}

impl<Name, Other, Table> IsKey<TableKey<Other, Table>> for AliasKey<Name> {
    type Out = False;
}

/// Raw SQL has no name to refer to it by.
impl<Key> IsKey<Key> for RawSource {
    type Out = False;
}

/// A column whose identity can be compared at the type level.
#[doc(hidden)]
pub trait KeyedColumn {
    /// A [`ColumnKey`], or [`NoColumn`].
    type Key;
}

/// The column at `Index`, in hex digits, of the table or view `Table`, read
/// from the source `Source`: the table itself, or an alias of it.
#[doc(hidden)]
pub struct ColumnKey<Source, Table, Index>(PhantomData<(Source, Table, Index)>);

/// The key of a source as a whole.
#[doc(hidden)]
pub struct NoColumn;

impl KeyedColumn for () {
    type Key = NoColumn;
}

/// The key of the column with key `Self` in a derived table named `Name`.
#[doc(hidden)]
pub trait DerivedKey<Name> {
    type Key;
}

impl<Name, Source, Table, Index> DerivedKey<Name> for ColumnKey<Source, Table, Index> {
    type Key = ColumnKey<AliasKey<crate::derived::DerivedName<Name>>, Table, Index>;
}

/// Whether two [`KeyedColumn::Key`]s are the same column: `Out` is [`True`] or
/// [`False`].
#[doc(hidden)]
pub trait SameColumn<Other> {
    type Out;
}

impl<S, T, I, R, U, J> SameColumn<ColumnKey<R, U, J>> for ColumnKey<S, T, I>
where
    I: NameEq<J>,
    I::Out: AndSameSource<T, U>,
    <I::Out as AndSameSource<T, U>>::Out: AndSameSource<S, R>,
{
    type Out = <<I::Out as AndSameSource<T, U>>::Out as AndSameSource<S, R>>::Out;
}

impl<S, T, I> SameColumn<NoColumn> for ColumnKey<S, T, I> {
    type Out = False;
}

impl<S, T, I> SameColumn<ColumnKey<S, T, I>> for NoColumn {
    type Out = False;
}

impl SameColumn<Self> for NoColumn {
    type Out = True;
}

/// Compares two sources only when `Self` is [`True`].
#[doc(hidden)]
pub trait AndSameSource<A, B> {
    type Out;
}

impl<A: ScopeEntry<Key: IsKey<B::Key>>, B: ScopeEntry> AndSameSource<A, B> for True {
    type Out = <A::Key as IsKey<B::Key>>::Out;
}

impl<A, B> AndSameSource<A, B> for False {
    type Out = Self;
}

/// Finds the first source in a scope list that is the table `Table`,
/// compared by SQL name.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Table}` is not in this query's FROM/JOIN scope",
    label = "this expression reads a table that the query never joins",
    note = "add the table with .from(...) or a .join(...) before using its columns"
)]
pub trait FindTable<Table> {
    type Nullable: Nullability;
}

impl<Table, Head, Tail> FindTable<Table> for Cons<Head, Tail>
where
    Table: ScopeEntry,
    Head: ScopeEntry,
    Head::Key: IsKey<Table::Key>,
    <Head::Key as IsKey<Table::Key>>::Out: FoundOr<Head::Nullable, Tail, Table>,
{
    type Nullable =
        <<Head::Key as IsKey<Table::Key>>::Out as FoundOr<Head::Nullable, Tail, Table>>::Nullable;
}

/// Continues a [`FindTable`] search: [`True`] stops at the head, [`False`]
/// searches the tail.
#[doc(hidden)]
pub trait FoundOr<Nullable, Rest, Table> {
    type Nullable: Nullability;
}

impl<N: Nullability, Rest, Table> FoundOr<N, Rest, Table> for True {
    type Nullable = N;
}

impl<N, Rest, Table> FoundOr<N, Rest, Table> for False
where
    Rest: FindTable<Table>,
{
    type Nullable = Rest::Nullable;
}

/// Ends a scope that is itself inside a query not yet known: a derived table
/// or CTE is named before the query that reads it is written.
///
/// A table or view that is not in the inner scope belongs to that outer
/// query, whose joins may make it NULL.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OuterQuery;

impl crate::TypeSet for OuterQuery {}

impl<Table> FindTable<Table> for OuterQuery {
    type Nullable = Null;
}

/// Whether a list of sources contains the source with key `Self`: `Out` is
/// [`True`] or [`False`].
#[doc(hidden)]
pub trait FoundIn<Sources> {
    type Out;
}

impl<Name, Table, Sources> FoundIn<Sources> for TableKey<Name, Table>
where
    Sources: HasKey<Self>,
{
    type Out = Sources::Out;
}

impl<Name, Sources> FoundIn<Sources> for AliasKey<Name>
where
    Sources: HasKey<Self>,
{
    type Out = Sources::Out;
}

impl<Sources> FoundIn<Sources> for RawSource {
    type Out = False;
}

/// [`FoundIn`], from the side of the list.
#[doc(hidden)]
pub trait HasKey<Key> {
    type Out;
}

impl<Key> HasKey<Key> for Nil {
    type Out = False;
}

impl<Key, Head, Tail> HasKey<Key> for Cons<Head, Tail>
where
    Head: ScopeEntry,
    Head::Key: IsKey<Key>,
    <Head::Key as IsKey<Key>>::Out: OrHasKey<Key, Tail>,
{
    type Out = <<Head::Key as IsKey<Key>>::Out as OrHasKey<Key, Tail>>::Out;
}

/// Continues a [`HasKey`] search: [`True`] stops at the head, [`False`]
/// searches the tail.
#[doc(hidden)]
pub trait OrHasKey<Key, Tail> {
    type Out;
}

impl<Key, Tail> OrHasKey<Key, Tail> for True {
    type Out = Self;
}

impl<Key, Tail: HasKey<Key>> OrHasKey<Key, Tail> for False {
    type Out = Tail::Out;
}

/// The list of every source that is not in `Scope`, followed by the list
/// `Rest`.
///
/// A clause of a subquery reads those from the query around it, so each has
/// one value for the whole subquery. The scope check finds the ones that no
/// query has.
#[doc(hidden)]
pub struct Outside<Scope, Rest = Nil>(PhantomData<(Scope, Rest)>);

impl<Scope, Rest> crate::TypeSet for Outside<Scope, Rest> {}

impl<Scope, Rest> crate::Concat<Rest> for Outside<Scope> {
    type Output = Outside<Scope, Rest>;
}

impl<Key, Scope, Rest> HasKey<Key> for Outside<Scope, Rest>
where
    Scope: HasKey<Key>,
    Scope::Out: OutsideOr<Key, Rest>,
{
    type Out = <Scope::Out as OutsideOr<Key, Rest>>::Out;
}

/// Continues an [`Outside`] search: [`False`] is outside of the scope,
/// [`True`] searches the rest of the list.
#[doc(hidden)]
pub trait OutsideOr<Key, Rest> {
    type Out;
}

impl<Key, Rest> OutsideOr<Key, Rest> for False {
    type Out = True;
}

impl<Key, Rest: HasKey<Key>> OutsideOr<Key, Rest> for True {
    type Out = Rest::Out;
}

/// SELECT marker that also carries the query's scope and the sources its
/// clauses read.
///
/// `.from(...)` wraps the select marker (`SelectStar`, `SelectCols`, ...) in
/// this type, and each join and clause updates it.
///
/// - `Marker`: how rows decode (see [`crate::row`]).
/// - `Scope`: the FROM/JOIN sources, newest first.
/// - `Used`: a sources tree of every clause added so far (JOIN ON, WHERE,
///   GROUP BY, HAVING, ORDER BY), each wrapped in [`At`] with the scope it
///   was written against.
///
/// `Used` is checked by `.all()`, `.get()` and `.rows()` (through
/// [`MarkerScopeValidFor`](crate::row::MarkerScopeValidFor)). When the query
/// is used as a subquery, `Used` is checked against the outer query instead,
/// so a correlated subquery can read its outer query's tables.
pub struct Scoped<Marker, Scope, Used = ()>(PhantomData<(Marker, Scope, Used)>);

/// Reads the scope of a SELECT marker and records clause sources on it.
///
/// Builder methods such as `.r#where(expr)` use `M::With<E::Sources>` as the
/// new marker type, so the clause is checked later with the rest of the query.
pub trait HasScope {
    /// The FROM/JOIN sources.
    type Scope;
    /// Sources of every clause added so far.
    type Used;
    /// This marker after adding a clause that reads `Sources`, recorded
    /// against the current scope.
    type With<Sources>;
}

impl<Marker, Scope, Used> HasScope for Scoped<Marker, Scope, Used> {
    type Scope = Scope;
    type Used = Used;
    type With<Sources> = Scoped<Marker, Scope, (Used, At<Scope, Sources>)>;
}

// =============================================================================
// Sources tree
// =============================================================================

/// Sources-tree leaf: the expression reads the column `Column` of the source
/// `T` (a [`ScopeEntry`]).
///
/// `Column` is `()` when the expression reads the source as a whole.
pub struct Src<T, Column = ()>(PhantomData<(T, Column)>);

/// Sources-tree leaf: the expression reads some column of the source `T` (a
/// [`ScopeEntry`]), without recording which one.
///
/// [`erased`](crate::OrderExpr::erased) `ORDER BY` terms use it, so that terms
/// over different columns of a table have one type and fit in an array or an
/// `if`/`else`. GROUP BY checks accept it.
pub struct AnyColumn<T>(PhantomData<T>);

/// Sources-tree node that is NULL only when both sides are NULL, as in
/// `COALESCE(a, b)`.
pub struct Coalesce<A, B>(PhantomData<(A, B)>);

/// Sources that are scope-checked but never make the result NULL (used by
/// `IS NULL`, `COUNT`, `EXISTS`).
pub type ScopeOnly<S> = Coalesce<S, NonNull>;

/// Sources-tree node for what an aggregate reads: `S`, one value for each row
/// of a group rather than one for the group. They need not be grouped.
pub struct Aggregated<S>(PhantomData<S>);

/// Sources-tree node for what a window function reads (`sum(x) OVER (...)`).
pub struct Windowed<S>(PhantomData<S>);

/// Defines a trait of the sources trees that hold no [`Aggregated`] or no
/// [`Windowed`] node. `$allowed` is the node that may stay. A subquery ([`At`])
/// has its own rows, so it may hold anything.
macro_rules! sources_without {
    ($(#[$meta:meta])* $name:ident $(, $allowed:ident)?) => {
        $(#[$meta])*
        pub trait $name {}

        impl $name for () {}
        impl $name for NonNull {}
        impl $name for Null {}
        impl<T, Column> $name for Src<T, Column> {}
        impl<T> $name for AnyColumn<T> {}
        impl<A: $name, B: $name> $name for (A, B) {}
        impl<A: $name, B: $name> $name for Coalesce<A, B> {}
        impl<Scope, S> $name for At<Scope, S> {}
        impl<Check> $name for Checked<Check> {}
        $(impl<S: $name> $name for $allowed<S> {})?
    };
}

sources_without! {
    /// The sources of a condition or value that one row decides, as in WHERE,
    /// ON and an aggregate's argument.
    #[diagnostic::on_unimplemented(
        message = "an aggregate or a window function cannot be used here",
        label = "reads more than one row",
        note = "WHERE, ON, GROUP BY, FILTER, RETURNING and an aggregate's argument look at one row \
                at a time",
        note = "filter groups with `.having(...)`; for a window function, filter a derived table"
    )]
    RowSources
}

/// The answer to whether the value of an inserted row reads a column.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "the value of an inserted row cannot read a column",
    label = "there is no row to read it from",
    note = "insert a selected value with `db.insert(table).select(...)`"
)]
pub trait NoColumnRead {}

impl NoColumnRead for True {}

sources_without! {
    /// The sources of an expression without aggregates.
    #[diagnostic::on_unimplemented(
        message = "an aggregate is used in a query that returns plain rows",
        label = "this query has no GROUP BY and selects no aggregate",
        note = "add `.group_by(...)`; the relational query API cannot group"
    )]
    NoAggregates, Windowed
}

sources_without! {
    /// The sources of an expression without window functions.
    #[diagnostic::on_unimplemented(
        message = "a window function cannot be used here",
        label = "this query cannot have a window function",
        note = "HAVING, another window function and, on PostgreSQL, a query that locks rows cannot \
                use a window function; put it in a derived table"
    )]
    NoWindows, Aggregated
}

/// Whether a window function that reads the sources tree `Self` also groups
/// the rows of its query, because an aggregate is among what it reads:
/// `rank() OVER (ORDER BY count(*))`.
#[doc(hidden)]
pub trait WindowRows {
    /// [`Agg`] if it does, [`Scalar`] if not.
    type Aggregate: AggregateKind;
}

impl WindowRows for () {
    type Aggregate = Scalar;
}

impl WindowRows for NonNull {
    type Aggregate = Scalar;
}

impl WindowRows for Null {
    type Aggregate = Scalar;
}

impl<T, Column> WindowRows for Src<T, Column> {
    type Aggregate = Scalar;
}

impl<T> WindowRows for AnyColumn<T> {
    type Aggregate = Scalar;
}

impl<S> WindowRows for Aggregated<S> {
    type Aggregate = Agg;
}

impl<S: WindowRows> WindowRows for Windowed<S> {
    type Aggregate = S::Aggregate;
}

impl<A: WindowRows, B: WindowRows> WindowRows for (A, B) {
    type Aggregate = <A::Aggregate as AggregateKind>::Or<B::Aggregate>;
}

impl<A: WindowRows, B: WindowRows> WindowRows for Coalesce<A, B> {
    type Aggregate = <A::Aggregate as AggregateKind>::Or<B::Aggregate>;
}

/// A subquery groups its own rows.
impl<Scope, S> WindowRows for At<Scope, S> {
    type Aggregate = Scalar;
}

impl<Check> WindowRows for Checked<Check> {
    type Aggregate = Scalar;
}

/// The sources tree of one aggregate call, such as `sum(x)`.
///
/// `OVER` and `FILTER` belong to the call, so an expression around it, such as
/// `coalesce(sum(x), 0)`, has neither.
#[diagnostic::on_unimplemented(
    message = "`.over(...)` and `.filter(...)` need an aggregate call, not an expression around one",
    label = "not a single aggregate call",
    note = "call them on the aggregate itself: `coalesce(sum(x).over(window()), 0)`"
)]
pub trait AggregateCall {
    /// What the aggregate's arguments read.
    type Arguments;
}

impl<S> AggregateCall for Aggregated<S> {
    type Arguments = S;
}

/// Raw SQL typed as an aggregate.
impl AggregateCall for () {
    type Arguments = ();
}

/// Every source in the sources tree `Self` is in `Scope`.
///
/// This is the core scope check. It fails, with "`X` is not in this query's
/// FROM/JOIN scope", when a [`Src<T>`] in the tree names a source that
/// `Scope` does not contain. `Proof` is a witness type the compiler infers.
pub trait SourcesIn<Scope, Proof> {
    /// [`Null`] when an outer join can make the expression NULL even though
    /// its declared nullability says otherwise.
    type Nullable: Nullability;
}

impl<Scope> SourcesIn<Scope, ()> for () {
    type Nullable = NonNull;
}

impl<Scope> SourcesIn<Scope, ()> for NonNull {
    type Nullable = NonNull;
}

impl<Scope> SourcesIn<Scope, ()> for Null {
    type Nullable = Null;
}

impl<Scope, T, Column, Witness> SourcesIn<Scope, Witness> for Src<T, Column>
where
    T: ScopeEntry,
    Scope: ScopeContains<T::Key, Witness>,
{
    type Nullable = Scope::Nullable;
}

impl<Scope, T, Witness> SourcesIn<Scope, Witness> for AnyColumn<T>
where
    T: ScopeEntry,
    Scope: ScopeContains<T::Key, Witness>,
{
    type Nullable = Scope::Nullable;
}

impl<Scope, A, B, ProofA, ProofB> SourcesIn<Scope, (ProofA, ProofB)> for (A, B)
where
    A: SourcesIn<Scope, ProofA>,
    B: SourcesIn<Scope, ProofB>,
{
    type Nullable = <A::Nullable as Nullability>::Or<B::Nullable>;
}

impl<Scope, A, B, ProofA, ProofB> SourcesIn<Scope, (ProofA, ProofB)> for Coalesce<A, B>
where
    A: SourcesIn<Scope, ProofA>,
    B: SourcesIn<Scope, ProofB>,
{
    type Nullable = <A::Nullable as Nullability>::And<B::Nullable>;
}

impl<Scope, S, Proof> SourcesIn<Scope, Proof> for Aggregated<S>
where
    S: SourcesIn<Scope, Proof> + RowSources,
{
    type Nullable = S::Nullable;
}

impl<Scope, S, Proof> SourcesIn<Scope, Proof> for Windowed<S>
where
    S: SourcesIn<Scope, Proof> + NoWindows,
{
    type Nullable = S::Nullable;
}

/// Sources `S` read by a clause written against `Scope`.
///
/// They resolve against `Scope` first and then against the enclosing scope.
/// This is how a subquery's clauses can read the outer query's tables.
///
/// Never NULL by itself: a subquery's inner sources do not make the outer
/// expression NULL (the subquery operator decides that).
pub struct At<Scope, S>(PhantomData<(Scope, S)>);

impl<Outer, Scope, S, Proof> SourcesIn<Outer, Proof> for At<Scope, S>
where
    Scope: crate::Concat<Outer>,
    S: SourcesIn<<Scope as crate::Concat<Outer>>::Output, Proof>,
{
    type Nullable = NonNull;
}

/// Something to check about a query inside another, once the scope `Outer`
/// around it is known: the inner query may read the columns of that scope.
#[doc(hidden)]
pub trait QueryCheck<Outer, Proof> {}

/// Sources-tree leaf that reads nothing and holds when the [`QueryCheck`]
/// `Check` does.
#[doc(hidden)]
pub struct Checked<Check>(PhantomData<Check>);

impl<Outer, Check, Proof> SourcesIn<Outer, Proof> for Checked<Check>
where
    Check: QueryCheck<Outer, Proof>,
{
    type Nullable = NonNull;
}

/// Reduces a sources tree to a list of the tables it reads: every [`Src`]
/// leaf becomes [`AnyColumn`], and nullability, aggregates and window
/// functions are dropped.
pub trait WithoutColumns {
    /// The tables of `Self`, followed by the list `Rest`.
    type Tables<Rest>;
}

impl WithoutColumns for () {
    type Tables<Rest> = Rest;
}

impl WithoutColumns for NonNull {
    type Tables<Rest> = Rest;
}

impl WithoutColumns for Null {
    type Tables<Rest> = Rest;
}

impl<T, Column> WithoutColumns for Src<T, Column> {
    type Tables<Rest> = (AnyColumn<T>, Rest);
}

impl<T> WithoutColumns for AnyColumn<T> {
    type Tables<Rest> = (Self, Rest);
}

impl<A: WithoutColumns, B: WithoutColumns> WithoutColumns for (A, B) {
    type Tables<Rest> = A::Tables<B::Tables<Rest>>;
}

impl<A: WithoutColumns, B: WithoutColumns> WithoutColumns for Coalesce<A, B> {
    type Tables<Rest> = A::Tables<B::Tables<Rest>>;
}

impl<S: WithoutColumns> WithoutColumns for Aggregated<S> {
    type Tables<Rest> = S::Tables<Rest>;
}

impl<S: WithoutColumns> WithoutColumns for Windowed<S> {
    type Tables<Rest> = S::Tables<Rest>;
}

impl<Scope, S: WithoutColumns> WithoutColumns for At<Scope, S> {
    type Tables<Rest> = (At<Scope, S::Tables<()>>, Rest);
}

impl<Check> WithoutColumns for Checked<Check> {
    type Tables<Rest> = (Self, Rest);
}

/// The columns that a sources tree reads, as a `Cons` list.
pub trait ColumnsRead {
    /// The columns of `Self`, followed by the list `Rest`.
    type Columns<Rest>;
}

impl ColumnsRead for () {
    type Columns<Rest> = Rest;
}

impl ColumnsRead for NonNull {
    type Columns<Rest> = Rest;
}

impl ColumnsRead for Null {
    type Columns<Rest> = Rest;
}

impl<T, Column> ColumnsRead for Src<T, Column> {
    type Columns<Rest> = Cons<Column, Rest>;
}

impl<T> ColumnsRead for AnyColumn<T> {
    type Columns<Rest> = Rest;
}

impl<A: ColumnsRead, B: ColumnsRead> ColumnsRead for (A, B) {
    type Columns<Rest> = A::Columns<B::Columns<Rest>>;
}

impl<A: ColumnsRead, B: ColumnsRead> ColumnsRead for Coalesce<A, B> {
    type Columns<Rest> = A::Columns<B::Columns<Rest>>;
}

/// An aggregate has one value for the group, which tells none of the rows'
/// values.
impl<S> ColumnsRead for Aggregated<S> {
    type Columns<Rest> = Rest;
}

impl<S: ColumnsRead> ColumnsRead for Windowed<S> {
    type Columns<Rest> = S::Columns<Rest>;
}

impl<Scope, S: ColumnsRead> ColumnsRead for At<Scope, S> {
    type Columns<Rest> = S::Columns<Rest>;
}

impl<Check> ColumnsRead for Checked<Check> {
    type Columns<Rest> = Rest;
}

/// Sources a SELECT reads when it is used as a subquery expression.
///
/// A scoped query resolves its clauses and projection against its own
/// FROM/JOIN scope first ([`At`]); whatever does not resolve there must be a
/// source of the enclosing query (a correlated reference).
pub trait SelectSources {
    /// The sources tree the outer query must contain.
    type Sources;
    /// This marker without its clauses.
    type Selection;
}

impl SelectSources for crate::row::SelectStar {
    type Sources = ();
    type Selection = Self;
}

impl SelectSources for crate::row::SelectExpr {
    type Sources = ();
    type Selection = Self;
}

impl<R> SelectSources for crate::row::SelectAs<R> {
    type Sources = ();
    type Selection = Self;
}

impl<Cols> SelectSources for crate::row::SelectCols<Cols>
where
    Cols: crate::TupleList,
    Cols::List: crate::expr::ExprSources,
{
    type Sources = <Cols::List as crate::expr::ExprSources>::Sources;
    type Selection = Self;
}

impl<M: SelectSources, Scope, Used> SelectSources for Scoped<M, Scope, Used> {
    type Sources = (Used, At<Scope, M::Sources>);
    type Selection = Scoped<M, Scope>;
}

/// The marker of a compound query (`UNION`, `INTERSECT`, `EXCEPT`) built
/// from a query with marker `Self` and an operand with marker `Other`.
///
/// The compound decodes like the left query. The operand's sources are kept
/// so the compound is scope-checked as a whole. `Kind` is [`AddsRows`] or
/// [`FiltersRows`].
pub trait SetOperand<Other, Kind> {
    /// The marker of the compound query.
    type Combined;
}

impl<M, Scope, Used, Other: SelectSources, Kind: SetKind> SetOperand<Other, Kind>
    for Scoped<M, Scope, Used>
{
    type Combined = Scoped<
        M,
        Scope,
        (
            Used,
            (
                Other::Sources,
                Kind::Check<Scoped<M, Scope>, Other::Selection>,
            ),
        ),
    >;
}

/// Whether the rows of a set operation's second query are in its result.
#[doc(hidden)]
pub trait SetKind {
    /// What to check about the queries `Left` and `Right`, as a sources tree.
    type Check<Left, Right>;
}

/// `UNION`: the result has rows of both queries.
#[doc(hidden)]
pub struct AddsRows;

/// `INTERSECT` and `EXCEPT`: the result has rows of the first query only.
#[doc(hidden)]
pub struct FiltersRows;

impl SetKind for AddsRows {
    type Check<Left, Right> = Checked<crate::row::UnionRows<Left, Right>>;
}

impl SetKind for FiltersRows {
    type Check<Left, Right> = ();
}

/// Sources of a COALESCE-style operand: its declared nullability `N` plus
/// its sources `S`, which may add nullability from outer joins.
pub type Arg<N, S> = (N, S);

// =============================================================================
// Generic type lists
// =============================================================================

/// The `Cons` list `Self` contains the type `T`.
///
/// Used for column lists (GROUP BY keys, INSERT target columns), where the
/// elements are compared by type rather than by scope key. `Witness` is a
/// proof type the compiler infers ([`ScopeHere`] / [`ScopeThere`]).
#[diagnostic::on_unimplemented(
    message = "the column `{T}` is missing from the query's column list",
    label = "needs `{T}` in the column list",
    note = "after a set operation, ORDER BY takes only columns the first query selects",
    note = "an INSERT ... SELECT must fill every column that has no default"
)]
pub trait ListContains<T, Witness> {}

impl<Head, Tail> ListContains<Head, ScopeHere> for Cons<Head, Tail> {}

impl<Head, Tail, T, Witness> ListContains<T, ScopeThere<Witness>> for Cons<Head, Tail> where
    Tail: ListContains<T, Witness>
{
}

/// Every element of the `Cons` list `Required` is in the list `Self`.
pub trait ListIncludes<Required, Proof> {}

impl<List> ListIncludes<Nil, ()> for List {}

impl<List, Head, Tail, HeadProof, TailProof> ListIncludes<Cons<Head, Tail>, (HeadProof, TailProof)>
    for List
where
    List: ListContains<Head, HeadProof> + ListIncludes<Tail, TailProof>,
{
}

// =============================================================================
// Joins
// =============================================================================

/// Join kind for [`JoinStep`]: `JOIN`, `INNER JOIN` or `CROSS JOIN`. No
/// source becomes nullable.
#[derive(Debug, Clone, Copy, Default)]
pub struct InnerJoin;
/// Join kind for [`JoinStep`]: `LEFT [OUTER] JOIN`. The joined source can
/// be NULL.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeftJoin;
/// Join kind for [`JoinStep`]: `RIGHT [OUTER] JOIN`. Every source already
/// in scope can be NULL.
#[derive(Debug, Clone, Copy, Default)]
pub struct RightJoin;
/// Join kind for [`JoinStep`]: `FULL [OUTER] JOIN`. Every source can be
/// NULL.
#[derive(Debug, Clone, Copy, Default)]
pub struct FullJoin;

/// Join kind for [`JoinStep`]: `[INNER|LEFT|CROSS] JOIN LATERAL` (`Kind` is
/// [`InnerJoin`] or [`LeftJoin`]). The joined subquery may read the sources
/// joined before it.
pub struct Lateral<Kind>(PhantomData<Kind>);

/// Wraps every entry of a scope list in [`OuterJoined`].
#[doc(hidden)]
pub trait OuterJoinScope {
    type Out;
}

impl OuterJoinScope for Nil {
    type Out = Self;
}

impl<Head, Tail: OuterJoinScope> OuterJoinScope for Cons<Head, Tail> {
    type Out = Cons<OuterJoined<Head>, Tail::Out>;
}

/// How a select marker's row type changes when `Joined` is joined.
///
/// `SELECT *` grows the row by the joined model (wrapped in `Option` on the
/// nullable side). Every other marker keeps its row.
#[doc(hidden)]
pub trait JoinRow<Row, Joined, Kind> {
    type Row;
}

/// The marker and row type after joining `Joined` with join kind `Kind`
/// ([`InnerJoin`], [`LeftJoin`], [`RightJoin`], [`FullJoin`] or
/// [`Lateral`]).
///
/// Join builder methods use this to compute their return type. It pushes
/// `Joined` onto the scope, wrapping the sources an outer join can leave
/// NULL in [`OuterJoined`].
///
/// `On` is the sources tree of the join's `ON` condition. It is recorded
/// against the scope that includes `Joined`, which is exactly what the
/// condition may reference (plus the enclosing query, for a correlated
/// subquery). The joined source's own [`ScopeEntry::Sources`] resolve against
/// the enclosing query only, or against the new scope for a [`Lateral`] join.
/// Nothing is checked here; the check happens at the terminal method.
pub trait JoinStep<Row, Joined, Kind, On = ()> {
    /// The new marker, with `Joined` pushed into its scope.
    type Marker;
    /// The new inferred row type.
    type Row;
}

/// Records a join's sources on a marker whose scope became `NewScope`.
type Joined<M, NewScope, Used, Free, On> = Scoped<M, NewScope, ((Used, Free), At<NewScope, On>)>;

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, InnerJoin, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, InnerJoin>,
    J: ScopeEntry,
{
    type Marker = Joined<M, Cons<J, Scope>, Used, J::Sources, On>;
    type Row = M::Row;
}

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, LeftJoin, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, LeftJoin>,
    J: ScopeEntry,
{
    type Marker = Joined<M, Cons<OuterJoined<J>, Scope>, Used, J::Sources, On>;
    type Row = M::Row;
}

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, RightJoin, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, RightJoin>,
    J: ScopeEntry,
    Scope: OuterJoinScope,
{
    type Marker = Joined<M, Cons<J, Scope::Out>, Used, J::Sources, On>;
    type Row = M::Row;
}

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, FullJoin, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, FullJoin>,
    J: ScopeEntry,
    Scope: OuterJoinScope,
{
    type Marker = Joined<M, Cons<OuterJoined<J>, Scope::Out>, Used, J::Sources, On>;
    type Row = M::Row;
}

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, Lateral<InnerJoin>, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, InnerJoin>,
    J: ScopeEntry,
{
    type Marker = Joined<M, Cons<J, Scope>, Used, (), (On, J::Sources)>;
    type Row = M::Row;
}

impl<M, Scope, Used, Row, J, On> JoinStep<Row, J, Lateral<LeftJoin>, On> for Scoped<M, Scope, Used>
where
    M: JoinRow<Row, J, LeftJoin>,
    J: ScopeEntry,
{
    type Marker = Joined<M, Cons<OuterJoined<J>, Scope>, Used, (), (On, J::Sources)>;
    type Row = M::Row;
}

/// The marker after `.from(source)`: `M` wrapped in [`Scoped`] with `Source`
/// as the only scope entry.
pub type FromMarker<M, Source> = Scoped<M, Cons<Source, Nil>, <Source as ScopeEntry>::Sources>;
