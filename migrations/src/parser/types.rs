//! What the schema parser reads, for every dialect.
//!
//! The `spec` of an item holds what its attributes mean, read as the macros
//! read them, and the SQL names and types that follow from its Rust ones.
//! `attr`, `attrs` and `ty` hold the source text instead.

use std::collections::HashMap;

use drizzle_types::Dialect;
use drizzle_types::mysql::ddl::{
    IndexAlgorithm, IndexLock, IndexMethod, InlineType, ViewAlgorithm, ViewCheckOption,
    ViewSqlSecurity,
};

use super::names::{path_text, split};
use crate::attributes::{mysql, option_inner, postgres, sqlite};

pub use crate::attributes::GeneratedColumn;
pub use crate::attributes::postgres::Identity;

/// What a field says about its column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnSpec {
    /// The column's name: the `name` key, or the field's in snake case.
    pub name: String,
    /// The SQL type, or that of an array's elements. `None` when only the
    /// Rust type's `Drizzle*Column` impl knows it, which the parser cannot
    /// run.
    pub sql_type: Option<String>,
    /// Whether the column is a PostgreSQL array.
    pub is_array: bool,
    /// Whether the field is an `Option`.
    pub nullable: bool,
    pub primary: bool,
    pub unique: bool,
    /// `autoincrement` (SQLite) or `auto_increment` (MySQL).
    pub autoincrement: bool,
    /// Whether the column says that it stores an `enum`.
    pub is_enum: bool,
    /// Whether the type is `serial` or one of its sizes (PostgreSQL).
    pub is_serial: bool,
    /// `identity(...)` (PostgreSQL).
    pub identity: Option<Identity>,
    pub generated: Option<GeneratedColumn>,
    /// The SQL after `DEFAULT`.
    pub default: Option<String>,
    /// The enum variant that `default` names, until the enum is known: it
    /// decides whether the column stores the variant's label or its number.
    pub(crate) default_variant: Option<String>,
    /// Whether the application gives the default, which is no part of the
    /// database's schema.
    pub has_default_fn: bool,
    pub check: Option<String>,
    /// `references = Table::column` and the options of the foreign key.
    pub references: Option<ForeignKeySpec>,
    pub collate: Option<String>,
    /// The character set (MySQL).
    pub charset: Option<String>,
    /// The value the column takes when its row changes (MySQL).
    pub mysql_on_update: Option<String>,
    /// The schema of the column's type, if it is an enum of its own
    /// (PostgreSQL).
    pub type_schema: Option<String>,
    /// The values of an `ENUM` or `SET` (MySQL).
    pub mysql_values: Option<InlineType>,
    /// The column's comment: the field's doc comment on PostgreSQL, the
    /// `comment` key on MySQL.
    pub comment: Option<String>,
    /// The `key = value` pairs as they are written.
    pub(crate) named_values: Vec<(String, String)>,
}

/// A foreign key of a field or a table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignKeySpec {
    /// Fields of the declaring table.
    pub columns: Vec<String>,
    /// The [path](field@ParsedTable::path) of the referenced table.
    pub target: String,
    /// Fields of the referenced table.
    pub target_columns: Vec<String>,
    /// The explicit constraint name.
    pub name: Option<String>,
    /// The `ON DELETE` action in its SQL spelling (`"SET NULL"`).
    pub on_delete: Option<&'static str>,
    /// The `ON UPDATE` action in its SQL spelling.
    pub on_update: Option<&'static str>,
    pub deferrable: bool,
    pub initially_deferred: bool,
}

/// A table's `unique(...)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UniqueSpec {
    /// Fields of the table.
    pub columns: Vec<String>,
    /// The explicit constraint name.
    pub name: Option<String>,
    pub nulls_not_distinct: bool,
    pub deferrable: bool,
    pub initially_deferred: bool,
}

/// A table's `check(...)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckSpec {
    /// The explicit constraint name.
    pub name: Option<String>,
    pub expr: String,
}

/// What a table attribute says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSpec {
    /// The table's name: the `name` key, or the struct's in snake case.
    pub name: String,
    /// The schema (PostgreSQL).
    pub schema: Option<String>,
    /// The database (MySQL).
    pub database: Option<String>,
    /// `STRICT` (SQLite).
    pub strict: bool,
    /// `WITHOUT ROWID` (SQLite).
    pub without_rowid: bool,
    /// `UNLOGGED` (PostgreSQL).
    pub unlogged: bool,
    /// `TEMPORARY` (PostgreSQL, MySQL).
    pub temporary: bool,
    /// Whether row-level security is on (PostgreSQL).
    pub rls: bool,
    /// The parent table (PostgreSQL).
    pub inherits: Option<String>,
    /// The tablespace (PostgreSQL).
    pub tablespace: Option<String>,
    /// The storage engine (MySQL).
    pub engine: Option<String>,
    /// The default character set (MySQL).
    pub charset: Option<String>,
    /// The default collation (MySQL).
    pub collate: Option<String>,
    /// The table's comment: its doc comment or, on MySQL, the `comment` key.
    pub comment: Option<String>,
    /// The explicit name of the primary key (SQLite, PostgreSQL).
    pub primary_key_name: Option<String>,
    /// The table's own `foreign_key(...)`s; see [`ParsedTable::foreign_keys`].
    pub foreign_keys: Vec<ForeignKeySpec>,
    pub uniques: Vec<UniqueSpec>,
    pub checks: Vec<CheckSpec>,
    /// The `key = value` pairs as they are written.
    pub(crate) named_values: Vec<(String, String)>,
}

/// What an index says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexSpec {
    /// The index's name: the `name` key, or one made from the struct's.
    pub name: String,
    /// The [path](field@ParsedTable::path) of the indexed table.
    pub table: String,
    pub columns: Vec<IndexColumnSpec>,
    pub unique: bool,
    /// The predicate of a partial index (SQLite, PostgreSQL).
    pub where_clause: Option<String>,
    /// Whether the index is created without blocking writes (PostgreSQL).
    pub concurrent: bool,
    /// The access method, if one is written (PostgreSQL).
    pub method: Option<String>,
    /// The access method, if one is written (MySQL).
    pub mysql_using: Option<IndexMethod>,
    pub mysql_algorithm: Option<IndexAlgorithm>,
    pub mysql_lock: Option<IndexLock>,
}

/// A column of an index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexColumnSpec {
    /// The field of the table.
    pub column: String,
    /// `#[index(...)]` on the column of an index of each dialect.
    pub sqlite: sqlite::IndexColumnAttributes,
    pub postgres: postgres::IndexColumnAttributes,
    pub mysql: mysql::IndexColumnAttributes,
}

/// A table struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedTable {
    pub name: String,
    /// The struct's path in the parsed files, such as `auth::Users`: its
    /// modules, those of its file included, and its name.
    pub path: String,
    /// The table attribute as written, such as `#[SQLiteTable(strict)]`.
    pub attr: String,
    pub fields: Vec<ParsedField>,
    pub dialect: Dialect,
    /// What the table attribute means.
    pub spec: TableSpec,
    /// Position in the source, which orders the entities of a snapshot.
    pub(crate) order: usize,
}

/// An index struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedIndex {
    pub name: String,
    /// The struct's path in the parsed files, see [`ParsedTable::path`](field@ParsedTable::path).
    pub path: String,
    /// The index attribute as written, such as `#[SQLiteIndex(unique)]`.
    pub attr: String,
    /// The columns as written, such as `Users::id`.
    pub columns: Vec<String>,
    pub dialect: Dialect,
    /// What the index attribute means.
    pub spec: IndexSpec,
    /// Source position, see [`ParsedTable::order`].
    pub(crate) order: usize,
}

/// A schema struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedSchema {
    /// The struct's path in the parsed files, see [`ParsedTable::path`](field@ParsedTable::path).
    pub path: String,
    pub name: String,
    /// Field name to type, as written.
    pub members: HashMap<String, String>,
    pub dialect: Dialect,
    /// The paths of the member types, in field order.
    pub(crate) member_types: Vec<String>,
}

/// A field of a table or view struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedField {
    pub name: String,
    /// Rust type source text, such as `i64` or `Option<String>`.
    pub ty: String,
    /// The attributes as written, without doc comments and `cfg`s.
    pub attrs: Vec<String>,
    /// What the attributes and the type mean.
    pub spec: ColumnSpec,
}

/// How a `PostgresEnum` is stored, decided like the derive does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PgEnumStorage {
    /// A native enum type: `CREATE TYPE <ident> AS ENUM (...)`.
    #[default]
    Native,
    /// `#[postgres_enum(text)]`: the variant name in a `text` column, no type.
    Text,
    /// Explicit discriminants or an integer `#[repr]`: the discriminant in an
    /// integer column sized by the repr (`smallint`, `integer`, `bigint`).
    Integer(&'static str),
}

impl PgEnumStorage {
    /// The column type of a non-native enum; `None` for a native enum,
    /// whose column type is the enum's own name.
    #[must_use]
    pub const fn column_type(self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Text => Some("text"),
            Self::Integer(sql_type) => Some(sql_type),
        }
    }
}

/// Parsed enum deriving `SQLiteEnum`, `PostgresEnum`, or `MySQLEnum`.
#[derive(Debug, Clone, Default)]
pub struct ParsedEnum {
    /// Variant discriminants in declaration order, resolved like the derive
    /// (explicit `= N`, otherwise one more than the previous variant).
    pub discriminants: Vec<i64>,
    /// Name of the Rust enum, and of the type of a native PostgreSQL enum.
    pub name: String,
    /// The enum's path in the parsed files, see [`ParsedTable::path`](field@ParsedTable::path).
    pub path: String,
    /// The labels: the names of the variants in declaration order.
    pub variants: Vec<String>,
    pub dialect: Dialect,
    /// `#[postgres_enum(schema = "...")]` (`PostgreSQL` only). `None` means
    /// the type is created in `public`.
    pub schema: Option<String>,
    /// Column storage. A `SQLite` enum is `Text` or `Integer` (its column is
    /// `INTEGER` whatever the size); a `MySQL` enum is always `Native`.
    pub storage: PgEnumStorage,
    /// Source position, see [`ParsedTable::order`].
    pub(crate) order: usize,
}

impl ParsedEnum {
    /// Which variant `default` is: its label or, if it is stored, its number.
    pub(crate) fn index_of(&self, default: &str) -> Option<usize> {
        let is_integer = matches!(self.storage, PgEnumStorage::Integer(_));
        let mut numbers = self.discriminants.iter().filter(|_| is_integer);
        let mut labels = self.variants.iter();
        labels
            .position(|label| label == default)
            .or_else(|| numbers.position(|number| number.to_string() == default))
    }
}

/// Parsed `#[SQLiteView]`, `#[PostgresView]`, or `#[MySQLView]` struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedView {
    pub name: String,
    /// The struct's path in the parsed files, see [`ParsedTable::path`](field@ParsedTable::path).
    pub path: String,
    /// The view attribute as written.
    pub attr: String,
    pub dialect: Dialect,
    /// The view's name: the `name` key, or the struct's in snake case.
    pub sql_name: String,
    /// `schema = "..."` (`PostgreSQL` only).
    pub schema: Option<String>,
    /// `DATABASE = "..."` / `SCHEMA = "..."` (`MySQL` only).
    pub database: Option<String>,
    /// `definition = "..."` literal SQL. `None` when the view uses the
    /// expression / `query(...)` forms, which the parser cannot evaluate
    /// (a warning is recorded in that case).
    pub definition: Option<String>,
    /// The view has a definition the parser cannot represent (expression or
    /// `query(...)` DSL form).
    pub has_opaque_definition: bool,
    /// `MATERIALIZED` (`PostgreSQL` only).
    pub materialized: bool,
    /// `EXISTING`.
    pub existing: bool,
    /// `WITH_NO_DATA` (`PostgreSQL` only).
    pub with_no_data: bool,
    /// `USING = "..."` (`PostgreSQL` only).
    pub using: Option<String>,
    /// `TABLESPACE = "..."` (`PostgreSQL` only).
    pub tablespace: Option<String>,
    /// `ALGORITHM = "..."` (`MySQL` only).
    pub mysql_algorithm: Option<ViewAlgorithm>,
    /// `SQL_SECURITY = "..."` (`MySQL` only).
    pub mysql_sql_security: Option<ViewSqlSecurity>,
    /// `CHECK_OPTION`, `CHECK_OPTION = "..."`, or `WITH_CHECK_OPTION = "..."`
    /// (`MySQL` only).
    pub mysql_check_option: Option<ViewCheckOption>,
    /// Source position, see [`ParsedTable::order`].
    pub(crate) order: usize,
}

/// Parsed `#[PostgresPolicy]` struct.
#[derive(Debug, Clone, Default)]
pub struct ParsedPolicy {
    pub name: String,
    /// The struct's path in the parsed files, see [`ParsedTable::path`](field@ParsedTable::path).
    pub path: String,
    /// The policy attribute as written.
    pub attr: String,
    pub dialect: Dialect,
    /// The [path](field@ParsedTable::path) of the policy's table.
    pub table: String,
    /// The policy's name: the `name` key, or the struct's in snake case.
    pub sql_name: String,
    /// Normalized `AS` clause (`PERMISSIVE` / `RESTRICTIVE`).
    pub as_clause: Option<&'static str>,
    /// Normalized `FOR` clause (`ALL` / `SELECT` / ...).
    pub for_clause: Option<&'static str>,
    /// `TO(...)` roles in declaration order.
    pub to: Vec<String>,
    /// `USING = "..."` expression.
    pub using: Option<String>,
    /// `WITH_CHECK = "..."` expression.
    pub with_check: Option<String>,
    /// Source position, see [`ParsedTable::order`].
    pub(crate) order: usize,
}

/// Everything the parser found, with its warnings and errors.
///
/// The keys of the maps are `"<dialect>:<path>"`, such as `sqlite:auth::Users`.
/// Use the methods, such as [`table`](Self::table), to look an item up.
#[derive(Debug, Clone, Default)]
pub struct ParseResult {
    pub tables: HashMap<String, ParsedTable>,
    pub indexes: HashMap<String, ParsedIndex>,
    /// The first schema struct in the source.
    pub schema: Option<ParsedSchema>,
    /// The first schema struct of each dialect, which selects that dialect's
    /// members.
    pub schemas: HashMap<Dialect, ParsedSchema>,
    /// The first schema struct's dialect, else the first
    /// non-SQLite table's, else SQLite. Snapshot building takes the dialect
    /// from config instead.
    pub dialect: Dialect,
    pub enums: HashMap<String, ParsedEnum>,
    pub views: HashMap<String, ParsedView>,
    pub policies: HashMap<String, ParsedPolicy>,
    /// What the parser recognized but cannot fully represent: opaque view
    /// definitions, items that differ by `cfg`, custom column types,
    /// unsupported default expressions, ...
    pub warnings: Vec<String>,
    /// Source that failed to parse, and attributes the macros would reject.
    /// The result is then incomplete, so do not diff it.
    pub errors: Vec<String>,
}

impl ParseResult {
    /// Whether the source declares nothing that a database would hold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
            && self.indexes.is_empty()
            && self.enums.is_empty()
            && self.views.is_empty()
            && self.policies.is_empty()
            && self.schemas.is_empty()
    }
}

impl ParsedTable {
    /// The foreign keys of the fields, then of the table.
    pub fn foreign_keys(&self) -> impl Iterator<Item = &ForeignKeySpec> + Clone {
        let on_fields = self.fields.iter();
        on_fields
            .filter_map(|field| field.spec.references.as_ref())
            .chain(&self.spec.foreign_keys)
    }

    pub(crate) fn foreign_keys_mut(&mut self) -> impl Iterator<Item = &mut ForeignKeySpec> {
        let on_fields = self.fields.iter_mut();
        on_fields
            .filter_map(|field| field.spec.references.as_mut())
            .chain(&mut self.spec.foreign_keys)
    }

    /// The columns with a unique constraint of their own. The only column of a
    /// primary key needs none.
    pub(crate) fn unique_columns(&self) -> impl Iterator<Item = &ColumnSpec> {
        let columns = self.fields.iter().map(|field| &field.spec);
        let key_columns = columns.clone().filter(|column| column.primary).count();
        columns.filter(move |column| column.unique && !(column.primary && key_columns == 1))
    }

    #[must_use]
    pub fn field(&self, name: &str) -> Option<&ParsedField> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// Whether the text of the table attribute contains `attr`.
    ///
    /// This also matches inside strings and longer words. To ask what the
    /// attribute means, use [`spec`](Self::spec).
    #[must_use]
    pub fn has_table_attr(&self, attr: &str) -> bool {
        self.attr.contains(attr)
    }

    /// The value of `key = value` in the table attribute, as written.
    #[must_use]
    pub fn attr_value(&self, key: &str) -> Option<String> {
        self.spec
            .named_values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    }

    /// The `schema` key of a PostgreSQL table.
    #[must_use]
    pub fn schema_name(&self) -> Option<String> {
        self.spec.schema.clone()
    }

    #[must_use]
    pub const fn is_strict(&self) -> bool {
        self.spec.strict
    }

    #[must_use]
    pub const fn is_without_rowid(&self) -> bool {
        self.spec.without_rowid
    }

    #[must_use]
    pub fn field_names(&self) -> Vec<&str> {
        self.fields.iter().map(|f| f.name.as_str()).collect()
    }
}

impl ParsedIndex {
    #[must_use]
    pub const fn is_unique(&self) -> bool {
        self.spec.unique
    }

    #[must_use]
    pub const fn is_concurrent(&self) -> bool {
        self.spec.concurrent
    }

    /// The PostgreSQL access method (`btree`, `gin`, ...), if one is written.
    #[must_use]
    pub fn method(&self) -> Option<String> {
        self.spec.method.clone()
    }

    /// The predicate of a partial index.
    #[must_use]
    pub fn where_clause(&self) -> Option<String> {
        self.spec.where_clause.clone()
    }

    /// The struct of the indexed table, if the index names one.
    #[must_use]
    pub fn table_name(&self) -> Option<&str> {
        Some(self.spec.table.as_str()).filter(|table| !table.is_empty())
    }
}

impl ParsedField {
    /// The path of the type, or of what is in its `Option`.
    pub(crate) fn type_path(&self) -> Option<String> {
        let ty = syn::parse_str::<syn::Type>(&self.ty).ok()?;
        let syn::Type::Path(path) = option_inner(&ty).unwrap_or(&ty) else {
            return None;
        };
        Some(path_text(&path.path))
    }

    /// Whether the text of any attribute contains `attr`.
    ///
    /// This also matches inside strings and longer words. To ask what the
    /// attributes mean, use [`spec`](Self::spec).
    #[must_use]
    pub fn has_attr(&self, attr: &str) -> bool {
        self.attrs.iter().any(|a| a.contains(attr))
    }

    /// The value of `key = value` in the attributes, as written.
    #[must_use]
    pub fn attr_value(&self, key: &str) -> Option<String> {
        self.spec
            .named_values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    }

    /// Every `key = value` pair of the attributes, as written.
    #[must_use]
    pub fn attr_values(&self) -> HashMap<String, String> {
        self.spec.named_values.iter().cloned().collect()
    }

    /// The attributes as written, joined into one string.
    #[must_use]
    pub fn column_attr(&self) -> String {
        self.attrs.join(", ")
    }

    /// Whether the field is an `Option`.
    #[must_use]
    pub const fn is_nullable(&self) -> bool {
        self.spec.nullable
    }

    #[must_use]
    pub const fn is_primary_key(&self) -> bool {
        self.spec.primary
    }

    #[must_use]
    pub const fn is_autoincrement(&self) -> bool {
        self.spec.autoincrement
    }

    #[must_use]
    pub const fn is_unique(&self) -> bool {
        self.spec.unique
    }

    /// The value of `default` as it is written; `spec.default` has the SQL.
    #[must_use]
    pub fn default_value(&self) -> Option<String> {
        self.attr_value("default")
    }

    /// The column the field references, such as `Users::id`.
    #[must_use]
    pub fn references(&self) -> Option<String> {
        self.attr_value("references")
    }

    /// The `on_delete` action as it is written; `spec.references` has the SQL.
    #[must_use]
    pub fn on_delete(&self) -> Option<String> {
        self.attr_value("on_delete")
    }

    /// The `on_update` action as it is written; `spec.references` has the SQL.
    #[must_use]
    pub fn on_update(&self) -> Option<String> {
        self.attr_value("on_update")
    }
}

impl ParseResult {
    /// The table with this path or, if no path matches, the first with this
    /// name.
    #[must_use]
    pub fn table(&self, name: &str, dialect: Dialect) -> Option<&ParsedTable> {
        find(&self.tables, dialect, name)
    }

    /// The index with this path or, if no path matches, the first with this
    /// name.
    #[must_use]
    pub fn index(&self, name: &str, dialect: Dialect) -> Option<&ParsedIndex> {
        find(&self.indexes, dialect, name)
    }

    /// The enum with this path or, if no path matches, the first with this
    /// name.
    #[must_use]
    pub fn parsed_enum(&self, name: &str, dialect: Dialect) -> Option<&ParsedEnum> {
        find(&self.enums, dialect, name)
    }

    /// The view with this path or, if no path matches, the first with this
    /// name.
    #[must_use]
    pub fn view(&self, name: &str, dialect: Dialect) -> Option<&ParsedView> {
        find(&self.views, dialect, name)
    }

    /// The policy with this path or, if no path matches, the first with this
    /// name.
    #[must_use]
    pub fn policy(&self, name: &str, dialect: Dialect) -> Option<&ParsedPolicy> {
        find(&self.policies, dialect, name)
    }

    /// The names of the table structs.
    #[must_use]
    pub fn table_names(&self) -> Vec<&str> {
        self.tables
            .values()
            .map(|table| table.name.as_str())
            .collect()
    }

    /// The names of the index structs.
    #[must_use]
    pub fn index_names(&self) -> Vec<&str> {
        self.indexes
            .values()
            .map(|index| index.name.as_str())
            .collect()
    }
}

/// An item of the schema.
pub(crate) trait Item: std::fmt::Debug + Clone {
    /// The items of the kind in `result`.
    fn all(result: &mut ParseResult) -> &mut HashMap<String, Self>;
    fn dialect(&self) -> Dialect;
    fn path(&self) -> &str;
    /// The item's position in the source.
    fn order(&self) -> usize;
    /// The item at another position.
    fn with_order(self, order: usize) -> Self;
}

macro_rules! items {
    ($($item:ident in $all:ident),*) => {$(
        impl Item for $item {
            fn all(result: &mut ParseResult) -> &mut HashMap<String, Self> {
                &mut result.$all
            }

            fn dialect(&self) -> Dialect {
                self.dialect
            }

            fn path(&self) -> &str {
                &self.path
            }

            fn order(&self) -> usize {
                self.order
            }

            fn with_order(self, order: usize) -> Self {
                Self { order, ..self }
            }
        }
    )*};
}

items!(
    ParsedTable in tables,
    ParsedIndex in indexes,
    ParsedEnum in enums,
    ParsedView in views,
    ParsedPolicy in policies
);

fn find<'a, T: Item>(items: &'a HashMap<String, T>, dialect: Dialect, path: &str) -> Option<&'a T> {
    items.get(&entity_key(dialect, path)).or_else(|| {
        items
            .values()
            .filter(|item| item.dialect() == dialect && split(item.path()).1 == path)
            .min_by_key(|item| item.order())
    })
}

/// The prefix of a dialect's keys.
pub(crate) const fn dialect_key(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::SQLite => "sqlite",
        Dialect::PostgreSQL => "postgres",
        Dialect::MySQL => "mysql",
    }
}

/// The `"<dialect>:<path>"` key of an item.
pub(crate) fn entity_key(dialect: Dialect, name: &str) -> String {
    format!("{}:{}", dialect_key(dialect), name)
}
