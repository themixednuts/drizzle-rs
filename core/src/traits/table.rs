use crate::prelude::*;
use crate::{ColumnRef, SQL, SQLParam, SQLSchema, SQLSchemaType, TableRef, ToSQL};
use core::marker::PhantomData;
use core::ops::Deref;

/// Insert-model state: the column `C` has a value.
pub struct ColumnSet<C>(PhantomData<C>);
/// Insert-model state: the column `C` has no value yet, so the insert leaves
/// it out.
pub struct ColumnNotSet<C>(PhantomData<C>);

/// Update-model state: no field set yet. Such a model cannot be passed to
/// `.set(...)`, so an `UPDATE` with an empty `SET` does not compile.
pub struct Empty;
/// Update-model state: at least one field set.
pub struct NonEmpty;

/// A type that stands for a SQL name, used to name aliases, CTEs, derived
/// tables and named expressions.
///
/// Define one with [`tag!`](crate::tag), which writes the hidden items too.
/// Because the name is part of the type, columns of `users.alias::<U>()` and
/// `users.alias::<V>()` are different types and cannot be mixed up.
pub trait Tag: 'static {
    /// The SQL name.
    const NAME: &'static str;
    /// `NAME` as a type, by which the scope and GROUP BY checks compare names.
    #[doc(hidden)]
    type Digits: crate::scope::NameEq<Self::Digits, Out = crate::scope::True>;
    /// The list of the sources whose row a primary key tells, of a `Source`
    /// with this name.
    #[doc(hidden)]
    type Keyed<Source>;
}

/// Defines a [`Tag`] type in one line.
///
/// # Examples
///
/// ```
/// # use drizzle_core::tag;
/// tag!(UsersAlias, "u");
///
/// let u = UsersAlias; // zero-sized, used as a type parameter
/// assert_eq!(<UsersAlias as drizzle_core::Tag>::NAME, "u");
/// ```
///
/// Visibility is supported:
///
/// ```
/// # use drizzle_core::tag;
/// tag!(pub MyTag, "my_tag");
/// ```
#[macro_export]
macro_rules! tag {
    ($vis:vis $name:ident, $sql_name:expr) => {
        $vis struct $name;
        impl $crate::Tag for $name {
            const NAME: &'static str = $sql_name;
            type Digits = $crate::name_digits!($sql_name);
            type Keyed<Source> = $crate::Cons<Source, $crate::Nil>;
        }
    };
}

/// A value of type `T` labelled with the [`Tag`] `Name` at the type level.
///
/// Dereferences to `T`.
#[derive(Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tagged<T, Name: Tag> {
    inner: T,
    _tag: PhantomData<fn() -> Name>,
}

impl<T: Copy, Name: Tag> Copy for Tagged<T, Name> {}

impl<T: Copy, Name: Tag> Clone for Tagged<T, Name> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, Name: Tag> Tagged<T, Name> {
    /// Wraps `inner`.
    pub const fn new(inner: T) -> Self {
        Self {
            inner,
            _tag: PhantomData,
        }
    }

    /// Returns the wrapped value.
    pub fn into_inner(self) -> T {
        self.inner
    }
}

impl<T, Name: Tag> Deref for Tagged<T, Name> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

/// A row to insert into a table: the `Insert*` model the table macros
/// generate.
///
/// A row need not set every column. The rows of one statement are rendered
/// against the columns that any of them sets, so each row lists the same
/// columns.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a row to insert",
    label = "not an insert model",
    note = "build the row with the table's `Insert*` model, such as `InsertUsers::new(...)`"
)]
pub trait SQLModel<'a, V: SQLParam> {
    /// Every column of the table, in declaration order.
    const COLUMNS: &'static [ColumnRef];

    /// Sets the element of `set` for each column this row has a value for.
    /// `set` has one element per column of [`COLUMNS`](Self::COLUMNS).
    fn mark_columns(&self, set: &mut [bool]);

    /// Appends the row's values for the columns in `set`, comma-separated.
    /// A column in `set` that this row leaves out gets its default.
    fn write_values(self, set: &[bool], sql: &mut SQL<'a, V>);

    /// The columns this row has a value for, in declaration order.
    fn columns(&self) -> Vec<ColumnRef> {
        let mut set = vec![false; Self::COLUMNS.len()];
        self.mark_columns(&mut set);
        columns_in(Self::COLUMNS, &set).copied().collect()
    }

    /// The row's values, comma-separated, in the order of
    /// [`columns`](Self::columns).
    fn values(self) -> SQL<'a, V>
    where
        Self: Sized,
    {
        let mut set = vec![false; Self::COLUMNS.len()];
        self.mark_columns(&mut set);
        let mut sql = SQL::empty();
        self.write_values(&set, &mut sql);
        sql
    }
}

/// The elements of `columns` whose element in `set` is `true`.
pub(crate) fn columns_in<'c>(
    columns: &'c [ColumnRef],
    set: &[bool],
) -> impl Iterator<Item = &'c ColumnRef> {
    columns
        .iter()
        .zip(set)
        .filter_map(|(column, set)| set.then_some(column))
}

/// What a `with_*` setter of an insert model takes for a column that may be
/// left out: a value for the column, or an `Option` of one.
///
/// `None` leaves the column to its database default. It also drops the value a
/// `DEFAULT_FN` gave the model. `Via` is inferred ([`Given`] or [`Optional`]).
///
/// `Field` is the model's field type, such as `SQLiteInsertValue`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a value for this column",
    label = "expected the column's type, an `Option` of it, or a placeholder"
)]
pub trait InsertArg<Field, Via> {
    /// The field's value.
    fn into_insert_value(self) -> Field;
}

/// [`InsertArg`] is a value.
#[derive(Debug, Clone, Copy)]
pub struct Given;

/// [`InsertArg`] is an `Option` of a value.
#[derive(Debug, Clone, Copy)]
pub struct Optional;

impl<T: Into<Field>, Field> InsertArg<Field, Given> for T {
    fn into_insert_value(self) -> Field {
        self.into()
    }
}

// The field types default to `Omit`.
impl<T: Into<Field>, Field: Default> InsertArg<Field, Optional> for Option<T> {
    fn into_insert_value(self) -> Field {
        self.map_or_else(Field::default, Into::into)
    }
}

/// A select model with a partial form, in which each field is optional.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not support partial field selection",
    label = "this table's Select model does not implement SQLPartial"
)]
pub trait SQLPartial<'a, Value: SQLParam> {
    /// The partial model: every field optional.
    type Partial: Default + 'a;

    /// Returns an empty partial model.
    #[must_use]
    fn partial() -> Self::Partial {
        Default::default()
    }
}

/// A table for the dialect whose value type is `Value`.
///
/// Generated by `#[SQLiteTable]`, `#[PostgresTable]` and `#[MySQLTable]`,
/// together with the table's models.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a SQL table for this dialect",
    label = "ensure this type was derived with #[SQLiteTable], #[PostgresTable], or #[MySQLTable]"
)]
pub trait SQLTable<'a, Type: SQLSchemaType, Value: SQLParam + 'a>:
    SQLSchema<'a, Type, Value> + SQLTableInfo + Default + Clone + Copy
{
    /// The model a selected row decodes into (`SelectUsers`).
    type Select: SQLPartial<'a, Value> + 'a;

    /// The model for inserting rows (`InsertUsers`). `T` tracks, at the
    /// type level, which fields have been set.
    type Insert<T>: SQLModel<'a, Value> + Default;

    /// The model for updating rows (`UpdateUsers`).
    type Update: ToSQL<'a, Value> + 'a;

    /// This table under the alias `Name`, for self-joins and CTEs.
    type Aliased<Name: Tag>: SQLTable<'a, Type, Value>;

    /// Returns this table aliased as `Name::NAME`: `"users" AS "u"`.
    fn alias<Name: Tag>() -> Self::Aliased<Name>;
}

/// A table's metadata as associated constants, generated by the table
/// macros.
///
/// Every `DrizzleTable` also implements [`SQLTableInfo`].
pub trait DrizzleTable: Send + Sync + 'static {
    /// Unqualified table name.
    const NAME: &'static str;

    /// Table name with its schema, if any (`schema.table`).
    const QUALIFIED_NAME: &'static str;

    /// Schema namespace, if any.
    const SCHEMA: Option<&'static str> = None;

    /// Names of tables this table depends on via foreign keys.
    const DEPENDENCY_NAMES: &'static [&'static str] = &[];

    /// Full table metadata.
    const TABLE_REF: TableRef;
}

// Every `DrizzleTable` is a `SQLTableInfo`.
impl<T: DrizzleTable> SQLTableInfo for T {
    fn name(&self) -> &'static str {
        T::NAME
    }

    fn schema(&self) -> Option<&'static str> {
        T::SCHEMA
    }

    fn qualified_name(&self) -> Cow<'static, str> {
        Cow::Borrowed(T::QUALIFIED_NAME)
    }
}

impl SQLTableInfo for TableRef {
    fn name(&self) -> &'static str {
        self.name
    }

    fn schema(&self) -> Option<&'static str> {
        self.schema
    }

    fn qualified_name(&self) -> Cow<'static, str> {
        Cow::Borrowed(self.qualified_name)
    }
}

impl<'a, Type, Value, T> SQLTable<'a, Type, Value> for &T
where
    Type: SQLSchemaType,
    Value: SQLParam + 'a,
    T: SQLTable<'a, Type, Value>,
    for<'r> &'r T: SQLSchema<'a, Type, Value> + SQLTableInfo + Default + Clone,
{
    type Select = T::Select;
    type Insert<I> = T::Insert<I>;
    type Update = T::Update;
    type Aliased<Name: Tag> = T::Aliased<Name>;

    fn alias<Name: Tag>() -> Self::Aliased<Name> {
        T::alias::<Name>()
    }
}

/// Runtime name information of a table, usable as a trait object.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement SQLTableInfo",
    label = "ensure this type was derived with #[SQLiteTable], #[PostgresTable], or #[MySQLTable]"
)]
pub trait SQLTableInfo: Send + Sync {
    /// Unqualified table name.
    fn name(&self) -> &'static str;

    /// Schema namespace for this table, if any.
    fn schema(&self) -> Option<&'static str> {
        None
    }

    /// Table name with its schema, if any (`schema.table`).
    fn qualified_name(&self) -> Cow<'static, str> {
        self.schema().map_or_else(
            || Cow::Borrowed(self.name()),
            |schema| Cow::Owned(format!("{schema}.{}", self.name())),
        )
    }
}

impl core::fmt::Debug for dyn SQLTableInfo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SQLTableInfo")
            .field("name", &self.name())
            .field("schema", &self.schema())
            .finish()
    }
}
