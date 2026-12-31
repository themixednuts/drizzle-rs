//! `PostgreSQL` indexes: [`IndexDef`] (const) and [`Index`] (runtime), with
//! their key parts and operator classes.
//!
//! Mirrors drizzle-kit's [`ddl.ts`](https://github.com/drizzle-team/drizzle-orm/blob/beta/drizzle-kit/src/dialects/postgres/ddl.ts).

use crate::alloc_prelude::*;
use crate::{Dialect, parens::strip_parentheses};

#[cfg(feature = "serde")]
use crate::serde_helpers::{cow_from_string, cow_option_from_string};

/// An operator class definition that can be built in a `const`.
///
/// Name a class to index a column with other operators than its type's default,
/// such as `jsonb_path_ops` or `text_pattern_ops`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct OpclassDef {
    /// Operator class name
    pub name: &'static str,
    /// Whether this is the default operator class
    #[cfg_attr(feature = "serde", serde(default))]
    pub default: bool,
}

impl OpclassDef {
    /// Creates an operator class definition.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            default: false,
        }
    }

    /// Converts to the runtime [`Opclass`].
    #[must_use]
    pub const fn into_opclass(self) -> Opclass {
        Opclass {
            name: Cow::Borrowed(self.name),
            default: self.default,
        }
    }
}

/// An operator class, as stored in migration snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct Opclass {
    /// Operator class name
    #[cfg_attr(feature = "serde", serde(deserialize_with = "cow_from_string"))]
    pub name: Cow<'static, str>,
    /// Whether this is the default operator class
    #[cfg_attr(feature = "serde", serde(default))]
    pub default: bool,
}

impl Opclass {
    /// Creates an operator class.
    #[must_use]
    pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            name: name.into(),
            default: false,
        }
    }

    /// Returns the operator class name.
    #[inline]
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl core::fmt::Display for OpclassDef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.name)
    }
}

impl core::fmt::Display for Opclass {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.name)
    }
}

/// An index column, as stored in migration snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct IndexColumn {
    /// Column name or expression
    #[cfg_attr(feature = "serde", serde(deserialize_with = "cow_from_string"))]
    pub value: Cow<'static, str>,
    /// Whether `value` is a SQL expression rather than a column name
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_expression: bool,
    /// `true` for `ASC`, `false` for `DESC`
    #[cfg_attr(feature = "serde", serde(default = "default_true"))]
    pub asc: bool,
    /// Whether NULLs sort first. As in `PostgreSQL`, [`desc`](Self::desc())
    /// sets it and an ascending column starts without it.
    #[cfg_attr(feature = "serde", serde(default))]
    pub nulls_first: bool,
    /// Operator class, such as `jsonb_path_ops`; `None` for the type's default
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub opclass: Option<Opclass>,
}

impl IndexColumn {
    /// Creates an index column.
    #[must_use]
    pub fn new(value: impl Into<Cow<'static, str>>) -> Self {
        Self {
            value: value.into(),
            is_expression: false,
            asc: true,
            nulls_first: false,
            opclass: None,
        }
    }

    /// Creates a key part for a SQL expression.
    #[must_use]
    pub fn expression(expr: impl Into<Cow<'static, str>>) -> Self {
        Self {
            value: expr.into(),
            is_expression: true,
            asc: true,
            nulls_first: false,
            opclass: None,
        }
    }

    /// Sorts descending, with `PostgreSQL`'s default for that, `NULLS FIRST`.
    #[must_use]
    pub const fn desc(mut self) -> Self {
        self.asc = false;
        self.nulls_first = true;
        self
    }

    /// Sorts NULLs first.
    #[must_use]
    pub const fn nulls_first(mut self) -> Self {
        self.nulls_first = true;
        self
    }

    /// Sorts NULLs last.
    #[must_use]
    pub const fn nulls_last(mut self) -> Self {
        self.nulls_first = false;
        self
    }

    /// Sets the operator class.
    #[must_use]
    pub fn with_opclass(mut self, opclass: Opclass) -> Self {
        self.opclass = Some(opclass);
        self
    }
}

impl IndexColumn {
    /// The column that is this key part. `None` for an expression.
    #[must_use]
    pub fn key_column(&self) -> Option<KeyColumn> {
        if !self.is_expression {
            return Some(KeyColumn {
                name: self.value.to_string(),
                collate: None,
            });
        }
        let mut key = self.value.trim();
        let mut collate = None;
        if let Some((collated, name)) = split_collation(key) {
            (key, collate) = (collated, Some(name));
        }
        while let Some(inner) = strip_parentheses(Dialect::PostgreSQL, key) {
            key = inner;
        }
        let name = identifier(key)?;
        Some(KeyColumn { name, collate })
    }
}

/// A column of an index, with its own collation.
///
/// An [`IndexColumn`] with a collation is an expression, which `PostgreSQL`
/// takes for the column.
///
/// # Examples
///
/// ```
/// use drizzle_types::postgres::ddl::{IndexColumn, KeyColumn};
///
/// let part = IndexColumn::expression(r#"email COLLATE "C""#);
/// let key = part.key_column().unwrap();
/// assert_eq!((&*key.name, key.collate.as_deref()), ("email", Some("C")));
///
/// assert_eq!(IndexColumn::expression("lower(email)").key_column(), None);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyColumn {
    /// Column name
    pub name: String,
    /// Collation, if it is not the column's own
    pub collate: Option<String>,
}

impl From<KeyColumn> for IndexColumn {
    fn from(column: KeyColumn) -> Self {
        let quote = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
        match column.collate {
            None => Self::new(column.name),
            Some(collate) => Self::expression(format!(
                "{} COLLATE {}",
                quote(&column.name),
                quote(&collate)
            )),
        }
    }
}

/// Splits `key COLLATE name` into the key and the collation's name.
///
/// `None` if there is no `COLLATE` at the end, if it belongs to a part of the
/// key only (`a || b COLLATE "C"`), or if the name has a schema.
///
/// # Examples
///
/// ```
/// use drizzle_types::postgres::ddl::split_collation;
///
/// let split = split_collation(r#"lower(email) COLLATE "C""#);
/// assert_eq!(split, Some(("lower(email)", "C".to_string())));
/// assert_eq!(split_collation(r#"a || b COLLATE "C""#), None);
/// ```
#[must_use]
pub fn split_collation(sql: &str) -> Option<(&str, String)> {
    let sql = sql.trim();
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let name_start = match sql.strip_suffix('"') {
        // The opening quote is the first that is not half of a doubled one.
        Some(mut rest) => loop {
            let quote = rest.rfind('"')?;
            match rest[..quote].strip_suffix('"') {
                Some(before) => rest = before,
                None => break quote,
            }
        },
        None => sql.rfind(|c| !is_name(c)).map(|at| at + 1)?,
    };
    let name = identifier(&sql[name_start..])?;
    let before = sql[..name_start].trim_end();
    let at = before.len().checked_sub("collate".len())?;
    let (key, keyword) = before.split_at_checked(at)?;
    if !keyword.eq_ignore_ascii_case("collate") || key.ends_with(is_name) {
        return None;
    }
    let key = key.trim_end();
    // `f(a)` is one operand, and so is `(a || b)`.
    let arguments = key.trim_start_matches(|c| is_name(c) || c == '.');
    let is_operand =
        identifier(key).is_some() || strip_parentheses(Dialect::PostgreSQL, arguments).is_some();
    is_operand.then_some((key, name))
}

/// The name that `sql` is, bare or in double quotes. `None` for other SQL.
fn identifier(sql: &str) -> Option<String> {
    if let Some(quoted) = sql.strip_prefix('"') {
        let name = quoted.strip_suffix('"')?;
        return (!name.replace("\"\"", "").contains('"')).then(|| name.replace("\"\"", "\""));
    }
    let is_bare = sql.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && sql
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    // PostgreSQL folds a bare name to lower case.
    is_bare.then(|| sql.to_ascii_lowercase())
}

impl From<IndexColumnDef> for IndexColumn {
    fn from(def: IndexColumnDef) -> Self {
        Self {
            value: Cow::Borrowed(def.value),
            is_expression: def.is_expression,
            asc: def.asc,
            nulls_first: def.nulls_first,
            opclass: def.opclass.map(OpclassDef::into_opclass),
        }
    }
}

impl From<OpclassDef> for Opclass {
    fn from(def: OpclassDef) -> Self {
        def.into_opclass()
    }
}

/// An index column definition that can be built in a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct IndexColumnDef {
    /// Column name or expression
    pub value: &'static str,
    /// Whether `value` is a SQL expression rather than a column name
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_expression: bool,
    /// `true` for `ASC`, `false` for `DESC`
    #[cfg_attr(feature = "serde", serde(default = "default_true"))]
    pub asc: bool,
    /// Whether NULLs sort first. As in `PostgreSQL`, [`desc`](Self::desc())
    /// sets it and an ascending column starts without it.
    #[cfg_attr(feature = "serde", serde(default))]
    pub nulls_first: bool,
    /// Operator class, such as `jsonb_path_ops`; `None` for the type's default
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub opclass: Option<OpclassDef>,
}

#[cfg(feature = "serde")]
const fn default_true() -> bool {
    true
}

impl IndexColumnDef {
    /// Creates an index column definition.
    #[must_use]
    pub const fn new(value: &'static str) -> Self {
        Self {
            value,
            is_expression: false,
            asc: true,
            nulls_first: false,
            opclass: None,
        }
    }

    /// Creates a key part for a SQL expression.
    #[must_use]
    pub const fn expression(expr: &'static str) -> Self {
        Self {
            value: expr,
            is_expression: true,
            asc: true,
            nulls_first: false,
            opclass: None,
        }
    }

    /// Sorts descending, with `PostgreSQL`'s default for that, `NULLS FIRST`.
    #[must_use]
    pub const fn desc(self) -> Self {
        Self {
            asc: false,
            nulls_first: true,
            ..self
        }
    }

    /// Sorts NULLs first.
    #[must_use]
    pub const fn nulls_first(self) -> Self {
        Self {
            nulls_first: true,
            ..self
        }
    }

    /// Sorts NULLs last.
    #[must_use]
    pub const fn nulls_last(self) -> Self {
        Self {
            nulls_first: false,
            ..self
        }
    }

    /// Sets the operator class.
    #[must_use]
    pub const fn opclass(self, opclass: OpclassDef) -> Self {
        Self {
            opclass: Some(opclass),
            ..self
        }
    }

    /// Sets the operator class by name.
    #[must_use]
    pub const fn opclass_name(self, name: &'static str) -> Self {
        Self {
            opclass: Some(OpclassDef::new(name)),
            ..self
        }
    }
}

/// An index definition that can be built in a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IndexDef {
    /// Schema name
    pub schema: &'static str,
    /// Parent table name
    pub table: &'static str,
    /// Index name
    pub name: &'static str,
    /// Whether the user gave the index name (rather than it being generated)
    pub name_explicit: bool,
    /// Key parts, in order
    pub columns: &'static [IndexColumnDef],
    /// `UNIQUE INDEX`
    pub is_unique: bool,
    /// `WHERE` condition of a partial index, as SQL
    pub where_clause: Option<&'static str>,
    /// Index method, such as `btree` (the default) or `gin`
    pub method: Option<&'static str>,
    /// Storage parameters: the SQL inside `WITH (...)`
    pub with: Option<&'static str>,
    /// `CREATE INDEX CONCURRENTLY`
    pub concurrently: bool,
}

impl IndexDef {
    /// Creates an index definition.
    #[must_use]
    pub const fn new(
        schema: &'static str,
        table: &'static str,
        name: &'static str,
        columns: &'static [IndexColumnDef],
    ) -> Self {
        Self {
            schema,
            table,
            name,
            name_explicit: false,
            columns,
            is_unique: false,
            where_clause: None,
            method: None,
            with: None,
            concurrently: false,
        }
    }

    /// Makes the index `UNIQUE`.
    #[must_use]
    pub const fn unique(self) -> Self {
        Self {
            is_unique: true,
            ..self
        }
    }

    /// Marks the name as given by the user.
    #[must_use]
    pub const fn explicit_name(self) -> Self {
        Self {
            name_explicit: true,
            ..self
        }
    }

    /// Sets the `WHERE` condition, making it a partial index.
    #[must_use]
    pub const fn where_clause(self, clause: &'static str) -> Self {
        Self {
            where_clause: Some(clause),
            ..self
        }
    }

    /// Sets the index method.
    #[must_use]
    pub const fn method(self, method: &'static str) -> Self {
        Self {
            method: Some(method),
            ..self
        }
    }

    /// Sets the storage parameters: the SQL inside `WITH (...)`.
    #[must_use]
    pub const fn with(self, params: &'static str) -> Self {
        Self {
            with: Some(params),
            ..self
        }
    }

    /// Builds the index with `CREATE INDEX CONCURRENTLY`.
    #[must_use]
    pub const fn concurrently(self) -> Self {
        Self {
            concurrently: true,
            ..self
        }
    }

    /// Converts to the runtime [`Index`].
    #[must_use]
    pub fn into_index(self) -> Index {
        Index {
            schema: Cow::Borrowed(self.schema),
            table: Cow::Borrowed(self.table),
            name: Cow::Borrowed(self.name),
            name_explicit: self.name_explicit,
            columns: self.columns.iter().map(|c| IndexColumn::from(*c)).collect(),
            is_unique: self.is_unique,
            where_clause: self.where_clause.map(Cow::Borrowed),
            method: self.method.map(Cow::Borrowed),
            with: self.with.map(Cow::Borrowed),
            concurrently: self.concurrently,
        }
    }
}

/// An index, as stored in migration snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct Index {
    /// Schema name
    #[cfg_attr(feature = "serde", serde(deserialize_with = "cow_from_string"))]
    pub schema: Cow<'static, str>,

    /// Parent table name
    #[cfg_attr(feature = "serde", serde(deserialize_with = "cow_from_string"))]
    pub table: Cow<'static, str>,

    /// Index name
    #[cfg_attr(feature = "serde", serde(deserialize_with = "cow_from_string"))]
    pub name: Cow<'static, str>,

    /// Whether the user gave the index name (rather than it being generated)
    #[cfg_attr(feature = "serde", serde(default))]
    pub name_explicit: bool,

    /// Key parts, in order
    pub columns: Vec<IndexColumn>,

    /// `UNIQUE INDEX`
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_unique: bool,

    /// `WHERE` condition of a partial index, as SQL
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            rename = "where",
            deserialize_with = "cow_option_from_string"
        )
    )]
    pub where_clause: Option<Cow<'static, str>>,

    /// Index method, such as `btree` (the default) or `gin`
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "cow_option_from_string"
        )
    )]
    pub method: Option<Cow<'static, str>>,

    /// Storage parameters: the SQL inside `WITH (...)`
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "cow_option_from_string"
        )
    )]
    pub with: Option<Cow<'static, str>>,

    /// `CREATE INDEX CONCURRENTLY`
    #[cfg_attr(feature = "serde", serde(default))]
    pub concurrently: bool,
}

impl Index {
    /// Creates an index.
    #[must_use]
    pub fn new(
        schema: impl Into<Cow<'static, str>>,
        table: impl Into<Cow<'static, str>>,
        name: impl Into<Cow<'static, str>>,
        columns: Vec<IndexColumn>,
    ) -> Self {
        Self {
            schema: schema.into(),
            table: table.into(),
            name: name.into(),
            name_explicit: false,
            columns,
            is_unique: false,
            where_clause: None,
            method: None,
            with: None,
            concurrently: false,
        }
    }

    /// Makes the index `UNIQUE`.
    #[must_use]
    pub const fn unique(mut self) -> Self {
        self.is_unique = true;
        self
    }

    /// Marks the name as given by the user.
    #[must_use]
    pub const fn explicit_name(mut self) -> Self {
        self.name_explicit = true;
        self
    }

    /// Returns the schema name.
    #[inline]
    #[must_use]
    pub fn schema(&self) -> &str {
        &self.schema
    }

    /// Returns the index name.
    #[inline]
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the table name.
    #[inline]
    #[must_use]
    pub fn table(&self) -> &str {
        &self.table
    }
}

impl Default for Index {
    fn default() -> Self {
        Self::new("public", "", "", vec![])
    }
}

impl From<IndexDef> for Index {
    fn from(def: IndexDef) -> Self {
        def.into_index()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_const_index_def() {
        const COLS: &[IndexColumnDef] = &[
            IndexColumnDef::new("email"),
            IndexColumnDef::new("created_at").desc(),
        ];

        const IDX: IndexDef = IndexDef::new("public", "users", "idx_users_email", COLS).unique();

        assert_eq!(IDX.name, "idx_users_email");
        assert_eq!(IDX.table, "users");
        const {
            assert!(IDX.is_unique);
        }
        assert_eq!(IDX.columns.len(), 2);
    }

    #[test]
    fn test_index_def_to_index() {
        const COLS: &[IndexColumnDef] = &[IndexColumnDef::new("email")];
        const DEF: IndexDef = IndexDef::new("public", "users", "idx_email", COLS).unique();

        let idx = DEF.into_index();
        assert_eq!(idx.name(), "idx_email");
        assert!(idx.is_unique);
        assert_eq!(idx.columns.len(), 1);
    }

    #[test]
    fn test_into_index() {
        const COLS: &[IndexColumnDef] = &[IndexColumnDef::new("email")];
        const DEF: IndexDef = IndexDef::new("public", "users", "idx_email", COLS).unique();
        let idx = DEF.into_index();

        assert_eq!(idx.name, Cow::Borrowed("idx_email"));
        assert!(idx.is_unique);
    }

    #[test]
    fn a_collation_is_of_the_whole_key() {
        for (sql, key, collation) in [
            (r#"email COLLATE "C""#, "email", "C"),
            (r#""a b" collate "x""y""#, r#""a b""#, "x\"y"),
            ("(a || b) COLLATE posix", "(a || b)", "posix"),
            (r#"app.f(a, (b)) COLLATE "C""#, "app.f(a, (b))", "C"),
        ] {
            assert_eq!(split_collation(sql), Some((key, collation.into())), "{sql}");
        }
        for sql in [
            "",
            "email",
            r#"a || b COLLATE "C""#,
            r#"(a) || (b) COLLATE "C""#,
            r#"email COLLATE pg_catalog."C""#,
            r#"xcollate "C""#,
        ] {
            assert_eq!(split_collation(sql), None, "{sql}");
        }
    }

    #[test]
    fn a_name_is_a_column() {
        for (sql, name) in [("id", "id"), ("(ID)", "id"), (r#""Id""#, "Id")] {
            let column = IndexColumn::expression(sql).key_column().expect(sql);
            assert_eq!(
                IndexColumn::from(column),
                IndexColumn::new(name.to_string())
            );
        }
        assert_eq!(IndexColumn::expression("id + 1").key_column(), None);
        assert_eq!(IndexColumn::expression("'id'").key_column(), None);
    }
}
