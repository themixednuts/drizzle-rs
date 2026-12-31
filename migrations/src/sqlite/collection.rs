//! [`SQLiteDDL`], the SQLite schema model, and its entity diff.
//!
//! Also adds SQLite lookups (`one`, `for_table`, `delete`) to
//! [`EntityCollection`]. Tables, indexes, views, and named constraints are
//! keyed by name; columns by `(table, name)`.

use super::ddl::{
    CheckConstraint, Column, ForeignKey, Index, PrimaryKey, SQLiteEntity, Table, UniqueConstraint,
    View,
};
use crate::collection::EntityCollection;
use crate::traits::EntityKind;
use drizzle_types::sqlite::SQLTypeCategory;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

impl EntityCollection<Table> {
    /// Finds the table `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&Table> {
        self.entities.iter().find(|t| t.name == name)
    }

    /// Removes and returns the table `name`.
    pub fn delete(&mut self, name: &str) -> Option<Table> {
        if let Some(pos) = self.entities.iter().position(|t| t.name == name) {
            Some(self.entities.remove(pos))
        } else {
            None
        }
    }
}

impl EntityCollection<Column> {
    /// Finds the column `name` of `table`.
    #[must_use]
    pub fn one(&self, table: &str, name: &str) -> Option<&Column> {
        self.entities
            .iter()
            .find(|c| c.table == table && c.name == name)
    }

    /// Returns the columns of `table`.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Vec<&Column> {
        self.entities.iter().filter(|c| c.table == table).collect()
    }

    /// Removes and returns the column `name` of `table`.
    pub fn delete(&mut self, table: &str, name: &str) -> Option<Column> {
        if let Some(pos) = self
            .entities
            .iter()
            .position(|c| c.table == table && c.name == name)
        {
            Some(self.entities.remove(pos))
        } else {
            None
        }
    }
}

impl EntityCollection<Index> {
    /// Finds the index `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&Index> {
        self.entities.iter().find(|i| i.name == name)
    }

    /// Returns the indexes of `table`.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Vec<&Index> {
        self.entities.iter().filter(|i| i.table == table).collect()
    }
}

impl EntityCollection<ForeignKey> {
    /// Finds the foreign key `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&ForeignKey> {
        self.entities.iter().find(|f| f.name == name)
    }

    /// Returns the foreign keys of `table`.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Vec<&ForeignKey> {
        self.entities.iter().filter(|f| f.table == table).collect()
    }
}

impl EntityCollection<PrimaryKey> {
    /// Returns the primary key of `table`, if any.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Option<&PrimaryKey> {
        self.entities.iter().find(|p| p.table == table)
    }
}

impl EntityCollection<UniqueConstraint> {
    /// Finds the constraint `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&UniqueConstraint> {
        self.entities.iter().find(|u| u.name == name)
    }

    /// Returns the constraints of `table`.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Vec<&UniqueConstraint> {
        self.entities.iter().filter(|u| u.table == table).collect()
    }
}

impl EntityCollection<CheckConstraint> {
    /// Finds the constraint `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&CheckConstraint> {
        self.entities.iter().find(|c| c.name == name)
    }

    /// Returns the constraints of `table`.
    #[must_use]
    pub fn for_table(&self, table: &str) -> Vec<&CheckConstraint> {
        self.entities.iter().filter(|c| c.table == table).collect()
    }
}

impl EntityCollection<View> {
    /// Finds the view `name`.
    #[must_use]
    pub fn one(&self, name: &str) -> Option<&View> {
        self.entities.iter().find(|v| v.name == name)
    }
}

/// A SQLite schema as one entity collection per kind.
#[derive(Debug, Clone, Default)]
pub struct SQLiteDDL {
    /// Tables.
    pub tables: EntityCollection<Table>,
    /// Columns.
    pub columns: EntityCollection<Column>,
    /// Indexes.
    pub indexes: EntityCollection<Index>,
    /// Foreign keys.
    pub fks: EntityCollection<ForeignKey>,
    /// Primary keys (at most one per table).
    pub pks: EntityCollection<PrimaryKey>,
    /// Unique constraints.
    pub uniques: EntityCollection<UniqueConstraint>,
    /// Check constraints.
    pub checks: EntityCollection<CheckConstraint>,
    /// Views.
    pub views: EntityCollection<View>,
}

impl SQLiteDDL {
    /// Creates an empty model.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sorts `entities` into their collections.
    #[must_use]
    pub fn from_entities(entities: Vec<SQLiteEntity>) -> Self {
        let mut ddl = Self::new();
        for entity in entities {
            ddl.push_entity(entity);
        }
        ddl
    }

    /// Adds `entity` to the matching collection.
    pub fn push_entity(&mut self, entity: SQLiteEntity) {
        match entity {
            SQLiteEntity::Table(t) => self.tables.push(t),
            SQLiteEntity::Column(c) => self.columns.push(c),
            SQLiteEntity::Index(i) => self.indexes.push(i),
            SQLiteEntity::ForeignKey(f) => self.fks.push(f),
            SQLiteEntity::PrimaryKey(p) => self.pks.push(p),
            SQLiteEntity::UniqueConstraint(u) => self.uniques.push(u),
            SQLiteEntity::CheckConstraint(c) => self.checks.push(c),
            SQLiteEntity::View(v) => self.views.push(v),
        };
    }

    /// Returns every entity in the order snapshots store them: tables,
    /// columns, indexes, foreign keys, primary keys, uniques, checks, views.
    #[must_use]
    pub fn to_entities(&self) -> Vec<SQLiteEntity> {
        let mut entities = Vec::new();

        for t in self.tables.list() {
            entities.push(SQLiteEntity::Table(t.clone()));
        }
        for c in self.columns.list() {
            entities.push(SQLiteEntity::Column(c.clone()));
        }
        for i in self.indexes.list() {
            entities.push(SQLiteEntity::Index(i.clone()));
        }
        for f in self.fks.list() {
            entities.push(SQLiteEntity::ForeignKey(f.clone()));
        }
        for p in self.pks.list() {
            entities.push(SQLiteEntity::PrimaryKey(p.clone()));
        }
        for u in self.uniques.list() {
            entities.push(SQLiteEntity::UniqueConstraint(u.clone()));
        }
        for c in self.checks.list() {
            entities.push(SQLiteEntity::CheckConstraint(c.clone()));
        }
        for v in self.views.list() {
            entities.push(SQLiteEntity::View(v.clone()));
        }

        entities
    }

    /// Returns `true` if every collection is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.tables.is_empty()
            && self.columns.is_empty()
            && self.indexes.is_empty()
            && self.fks.is_empty()
            && self.pks.is_empty()
            && self.uniques.is_empty()
            && self.checks.is_empty()
            && self.views.is_empty()
    }

    /// Returns the columns, keys, constraints and indexes of a table.
    #[must_use]
    pub fn table_entities<'a>(&'a self, table_name: &str) -> TableEntities<'a> {
        TableEntities {
            columns: self.columns.for_table(table_name),
            indexes: self.indexes.for_table(table_name),
            fks: self.fks.for_table(table_name),
            pk: self.pks.for_table(table_name),
            uniques: self.uniques.for_table(table_name),
            checks: self.checks.for_table(table_name),
        }
    }
}

/// The entities of one table; returned by [`SQLiteDDL::table_entities`].
pub struct TableEntities<'a> {
    pub columns: Vec<&'a Column>,
    pub indexes: Vec<&'a Index>,
    pub fks: Vec<&'a ForeignKey>,
    pub pk: Option<&'a PrimaryKey>,
    pub uniques: Vec<&'a UniqueConstraint>,
    pub checks: Vec<&'a CheckConstraint>,
}

pub use crate::traits::DiffType;

/// One created, dropped, or altered entity.
#[derive(Debug, Clone)]
pub struct EntityDiff {
    /// Create, drop, or alter.
    pub diff_type: DiffType,
    /// Entity kind.
    pub kind: EntityKind,
    /// Owning table, for table-level entities.
    pub table: Option<String>,
    /// Entity name.
    pub name: String,
    /// Always empty; compare [`left`](Self::left) and
    /// [`right`](Self::right) to see what changed.
    pub changes: HashMap<String, (String, String)>,
    /// The old entity; `None` for a create.
    pub left: Option<SQLiteEntity>,
    /// The new entity; `None` for a drop.
    pub right: Option<SQLiteEntity>,
}

/// Returns the entities that `right` adds, drops or changes from `left`.
#[must_use]
pub fn diff_ddl(left: &SQLiteDDL, right: &SQLiteDDL) -> Vec<EntityDiff> {
    let mut diffs = Vec::new();

    diff_entity_type(
        left.tables.list(),
        right.tables.list(),
        |t| t.name.to_string(),
        |t| SQLiteEntity::Table(t.clone()),
        None,
        EntityKind::Table,
        &mut diffs,
    );

    // Inline INTEGER PRIMARY KEY columns need context for the NOT NULL
    // reconciliation (emitters skip NOT NULL, PRAGMA reports 0, snapshots say
    // true), so collect them from both sides first.
    let integer_pks: HashSet<(String, String)> = inline_integer_pk_columns(left)
        .into_iter()
        .chain(inline_integer_pk_columns(right))
        .collect();
    diff_entity_type_with(
        left.columns.list(),
        right.columns.list(),
        |c| format!("{}:{}", c.table, c.name),
        |c| SQLiteEntity::Column(c.clone()),
        Some(&|c: &Column| c.table.to_string()),
        EntityKind::Column,
        |l, r| columns_equivalent(l, r, &integer_pks),
        &mut diffs,
    );

    diff_entity_type_with(
        left.indexes.list(),
        right.indexes.list(),
        |i| i.name.to_string(),
        |i| SQLiteEntity::Index(i.clone()),
        Some(&|i: &Index| i.table.to_string()),
        EntityKind::Index,
        indexes_equivalent,
        &mut diffs,
    );

    // Foreign keys by their columns and target, not by name: PRAGMA
    // foreign_key_list reports no names.
    diff_entity_type_with(
        left.fks.list(),
        right.fks.list(),
        fk_structural_key,
        |f| SQLiteEntity::ForeignKey(f.clone()),
        Some(&|f: &ForeignKey| f.table.to_string()),
        EntityKind::ForeignKey,
        foreign_keys_equivalent,
        &mut diffs,
    );

    // A primary key's name does not matter, since introspection may make it up.
    diff_entity_type_with(
        left.pks.list(),
        right.pks.list(),
        |p| p.table.to_string(),
        |p| SQLiteEntity::PrimaryKey(p.clone()),
        Some(&|p: &PrimaryKey| p.table.to_string()),
        EntityKind::PrimaryKey,
        primary_keys_equivalent,
        &mut diffs,
    );

    diff_entity_type(
        left.uniques.list(),
        right.uniques.list(),
        |u| u.name.to_string(),
        |u| SQLiteEntity::UniqueConstraint(u.clone()),
        Some(&|u: &UniqueConstraint| u.table.to_string()),
        EntityKind::UniqueConstraint,
        &mut diffs,
    );

    diff_entity_type(
        left.checks.list(),
        right.checks.list(),
        |c| c.name.to_string(),
        |c| SQLiteEntity::CheckConstraint(c.clone()),
        Some(&|c: &CheckConstraint| c.table.to_string()),
        EntityKind::CheckConstraint,
        &mut diffs,
    );

    diff_entity_type(
        left.views.list(),
        right.views.list(),
        |v| v.name.to_string(),
        |v| SQLiteEntity::View(v.clone()),
        None,
        EntityKind::View,
        &mut diffs,
    );

    diffs
}

fn diff_entity_type<T: Clone + PartialEq>(
    left: &[T],
    right: &[T],
    key_fn: impl Fn(&T) -> String,
    to_entity: impl Fn(&T) -> SQLiteEntity,
    table_fn: Option<&dyn Fn(&T) -> String>,
    kind: EntityKind,
    diffs: &mut Vec<EntityDiff>,
) {
    diff_entity_type_with(
        left,
        right,
        key_fn,
        to_entity,
        table_fn,
        kind,
        PartialEq::eq,
        diffs,
    );
}

#[allow(clippy::too_many_arguments)]
fn diff_entity_type_with<T: Clone>(
    left: &[T],
    right: &[T],
    key_fn: impl Fn(&T) -> String,
    to_entity: impl Fn(&T) -> SQLiteEntity,
    table_fn: Option<&dyn Fn(&T) -> String>,
    kind: EntityKind,
    equivalent: impl Fn(&T, &T) -> bool,
    diffs: &mut Vec<EntityDiff>,
) {
    let left_map: HashMap<String, &T> = left.iter().map(|e| (key_fn(e), e)).collect();
    let right_map: HashMap<String, &T> = right.iter().map(|e| (key_fn(e), e)).collect();

    for left_entity in left {
        let key = key_fn(left_entity);
        if !right_map.contains_key(&key) {
            diffs.push(EntityDiff {
                diff_type: DiffType::Drop,
                kind,
                table: table_fn.map(|f| f(left_entity)),
                name: key,
                changes: HashMap::new(),
                left: Some(to_entity(left_entity)),
                right: None,
            });
        }
    }

    for right_entity in right {
        let key = key_fn(right_entity);
        if !left_map.contains_key(&key) {
            diffs.push(EntityDiff {
                diff_type: DiffType::Create,
                kind,
                table: table_fn.map(|f| f(right_entity)),
                name: key,
                changes: HashMap::new(),
                left: None,
                right: Some(to_entity(right_entity)),
            });
        }
    }

    for left_entity in left {
        let key = key_fn(left_entity);
        if let Some(right_entity) = right_map.get(&key)
            && !equivalent(left_entity, right_entity)
        {
            diffs.push(EntityDiff {
                diff_type: DiffType::Alter,
                kind,
                table: table_fn.map(|f| f(right_entity)),
                name: key,
                changes: HashMap::new(),
                left: Some(to_entity(left_entity)),
                right: Some(to_entity(right_entity)),
            });
        }
    }
}

/// Strips one layer of outer balanced parentheses, if fully wrapped.
fn strip_outer_parens(expr: &str) -> &str {
    let expr = expr.trim();
    let bytes = expr.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'(' || bytes[bytes.len() - 1] != b')' {
        return expr;
    }
    let mut depth = 0i32;
    for (i, ch) in expr.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    if i == expr.len() - 1 {
                        return expr[1..expr.len() - 1].trim();
                    }
                    return expr;
                }
            }
            _ => {}
        }
    }
    expr
}

/// Normalizes a DEFAULT for comparison, by what SQLite stores for it in a
/// column of `sql_type`.
///
/// One layer of parentheses and the quoting style (`'x'` ≡ `"x"`) do not
/// matter. Under numeric affinity a number reads the same quoted or not and
/// in any spelling (`'7'` ≡ `7` ≡ `7.0`); under text affinity `'007'` and
/// `'7'` stay different. A quoted string never equals a bare keyword or
/// expression: `'CURRENT_TIMESTAMP'` is the text, `CURRENT_TIMESTAMP` the
/// time.
fn normalize_default_literal(default: &str, sql_type: &str) -> String {
    let s = strip_outer_parens(default);
    let bytes = s.as_bytes();
    let quoted = if bytes.len() >= 2 && bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'' {
        Some(s[1..s.len() - 1].replace("''", "'"))
    } else if bytes.len() >= 2 && bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"' {
        Some(s[1..s.len() - 1].replace("\"\"", "\""))
    } else {
        None
    };

    let ty = sql_type.to_ascii_uppercase();
    let numeric_affinity = ["INT", "REAL", "FLOA", "DOUB", "NUM", "DEC", "BOOL"]
        .iter()
        .any(|marker| ty.contains(marker));
    if numeric_affinity {
        let text = quoted.as_deref().unwrap_or(s);
        if let Ok(int) = text.parse::<i128>() {
            return format!("num:{int}");
        }
        if let Ok(float) = text.parse::<f64>()
            && float.is_finite()
        {
            // `7.0` is stored as the integer 7.
            return if float.fract() == 0.0 && float.abs() < 9.0e15 {
                format!("num:{}", float as i64)
            } else {
                format!("num:{float}")
            };
        }
        if quoted.is_none() {
            match s.to_ascii_lowercase().as_str() {
                "true" => return "num:1".to_string(),
                "false" => return "num:0".to_string(),
                _ => {}
            }
        }
    }
    // SQLite reads a bare identifier as a string (`DEFAULT hello` stores
    // 'hello'), except the keywords below.
    let bare_identifier = s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && ![
            "CURRENT_TIMESTAMP",
            "CURRENT_DATE",
            "CURRENT_TIME",
            "NULL",
            "TRUE",
            "FALSE",
        ]
        .iter()
        .any(|keyword| s.eq_ignore_ascii_case(keyword));
    match quoted {
        Some(text) => format!("str:{text}"),
        None if bare_identifier => format!("str:{s}"),
        // Text affinity stores a bare number as its text.
        None if !numeric_affinity && s.parse::<f64>().is_ok() => format!("str:{s}"),
        None => format!("expr:{s}"),
    }
}

/// Collects `(table, column)` pairs that render as inline `INTEGER PRIMARY
/// KEY` (single-column PK entity, or a lone column-level PK flag).
fn inline_integer_pk_columns(ddl: &SQLiteDDL) -> HashSet<(String, String)> {
    let mut out = HashSet::new();

    let mut candidates: Vec<(String, String)> = ddl
        .pks
        .list()
        .iter()
        .filter(|pk| pk.columns.len() == 1)
        .map(|pk| (pk.table.to_string(), pk.columns[0].to_string()))
        .collect();

    // Column-level flags: only a single flag column per table renders inline.
    let mut flag_pks: HashMap<String, Vec<String>> = HashMap::new();
    for c in ddl.columns.list() {
        if c.primary_key == Some(true) {
            flag_pks
                .entry(c.table.to_string())
                .or_default()
                .push(c.name.to_string());
        }
    }
    for (table, cols) in flag_pks {
        if let [col] = cols.as_slice() {
            candidates.push((table, col.clone()));
        }
    }

    for (table, col) in candidates {
        let is_integer = ddl
            .columns
            .one(&table, &col)
            // Only a declared type of exactly INTEGER aliases the rowid; the
            // emitters keep NOT NULL on any other primary key.
            .is_some_and(|c| c.sql_type.eq_ignore_ascii_case("integer"));
        if is_integer {
            out.insert((table, col));
        }
    }
    out
}

fn columns_equivalent(
    left: &Column,
    right: &Column,
    integer_pks: &HashSet<(String, String)>,
) -> bool {
    let normalize = |column: &Column| -> Column {
        let mut c = column.clone();
        c.sql_type = Cow::Owned(canonical_sqlite_type(&c.sql_type));
        // (a) ordinal position is introspection metadata, not schema shape
        c.ordinal_position = None;
        // Explicit `Some(false)` flags are equivalent to omitted flags
        if c.primary_key == Some(false) {
            c.primary_key = None;
        }
        if c.unique == Some(false) {
            c.unique = None;
        }
        if c.autoincrement == Some(false) {
            c.autoincrement = None;
        }
        // (b) inline INTEGER PRIMARY KEY: emitters skip NOT NULL and PRAGMA
        // reports 0 while snapshots say true. Both render the same, so
        // pin not_null for comparison purposes.
        if integer_pks.contains(&(c.table.to_string(), c.name.to_string())) {
            c.not_null = true;
        }
        // (c) default literal quoting/numeric normalization
        if let Some(default) = c.default.as_ref() {
            c.default = Some(Cow::Owned(normalize_default_literal(default, &c.sql_type)));
        }
        // Generated expressions: macro producers store `(expr)`, introspection
        // stores bare `expr`.
        if let Some(generated) = c.generated.as_mut() {
            generated.expression =
                Cow::Owned(strip_outer_parens(&generated.expression).to_string());
        }
        c
    };

    normalize(left) == normalize(right)
}

/// The schema code generator maps every SQLite TEXT-affinity declaration to
/// Rust `String`, which parses back to the canonical `TEXT` declaration.
/// SQLite does not enforce the width of `VARCHAR(n)`, so TEXT-affinity spelling
/// differences do not require a table rebuild. Likewise a `BOOLEAN` column
/// pulls as a `bool` field, which the schema declares `integer`.
fn canonical_sqlite_type(sql_type: &str) -> String {
    let normalized = sql_type.to_ascii_lowercase();
    if SQLTypeCategory::from_sql_type(&normalized) == SQLTypeCategory::Text {
        "text".to_string()
    } else if normalized == "boolean" {
        "integer".to_string()
    } else {
        normalized
    }
}

fn normalize_fk_action(action: &Option<Cow<'static, str>>) -> Option<Cow<'static, str>> {
    match action.as_deref() {
        None => None,
        Some(action) if action.eq_ignore_ascii_case("NO ACTION") => None,
        Some(action) => Some(Cow::Owned(action.to_ascii_uppercase())),
    }
}

/// Structural identity for a foreign key (used as the diff key): PRAGMA cannot
/// recover FK constraint names, so identity is the (table, columns, target
/// table, target columns) shape.
fn fk_structural_key(fk: &ForeignKey) -> String {
    let cols: Vec<&str> = fk.columns.iter().map(AsRef::as_ref).collect();
    let cols_to: Vec<&str> = fk.columns_to.iter().map(AsRef::as_ref).collect();
    format!(
        "{}({})->{}({})",
        fk.table,
        cols.join(","),
        fk.table_to,
        cols_to.join(",")
    )
}

/// `drizzle-kit` writes `"age" desc` for the column that is `"age" DESC` here.
fn indexes_equivalent(left: &Index, right: &Index) -> bool {
    let normalize = |index: &Index| {
        let mut index = index.clone();
        for column in &mut index.columns {
            if let Some(key) = column.key_column() {
                *column = key.into();
            }
        }
        index
    };
    normalize(left) == normalize(right)
}

fn foreign_keys_equivalent(left: &ForeignKey, right: &ForeignKey) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left.on_delete = normalize_fk_action(&left.on_delete);
    left.on_update = normalize_fk_action(&left.on_update);
    right.on_delete = normalize_fk_action(&right.on_delete);
    right.on_update = normalize_fk_action(&right.on_update);
    // (e) PRAGMAs report no names
    left.name = Cow::Borrowed("");
    right.name = Cow::Borrowed("");
    left.name_explicit = false;
    right.name_explicit = false;
    left == right
}

/// (d) primary keys compare by column set (order-insensitive), not name.
fn primary_keys_equivalent(left: &PrimaryKey, right: &PrimaryKey) -> bool {
    if left.table != right.table {
        return false;
    }
    let mut left_cols: Vec<&str> = left.columns.iter().map(AsRef::as_ref).collect();
    let mut right_cols: Vec<&str> = right.columns.iter().map(AsRef::as_ref).collect();
    left_cols.sort_unstable();
    right_cols.sort_unstable();
    left_cols == right_cols
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_comparison_follows_column_affinity() {
        let same = |a: &str, b: &str, ty: &str| {
            normalize_default_literal(a, ty) == normalize_default_literal(b, ty)
        };
        // Spelling-only differences.
        assert!(same("'x'", "\"x\"", "TEXT"));
        assert!(same("('x')", "'x'", "TEXT"));
        assert!(same("7", "'7'", "INTEGER"));
        assert!(same("0.0", "0", "REAL"));
        assert!(same("true", "1", "INTEGER"));
        assert!(same("(CURRENT_TIMESTAMP)", "CURRENT_TIMESTAMP", "TEXT"));
        // Real changes.
        assert!(!same("'007'", "'7'", "TEXT"));
        assert!(!same("'1.0'", "'1'", "TEXT"));
        assert!(!same("'CURRENT_TIMESTAMP'", "CURRENT_TIMESTAMP", "TEXT"));
        assert!(!same("'abc'", "(upper('abc'))", "TEXT"));
        // A bare identifier is read as a string; a bare number in a TEXT
        // column is stored as its text.
        assert!(same("hello", "'hello'", "TEXT"));
        assert!(!same("0.0", "0", "TEXT"));
    }

    #[test]
    fn boolean_keyword_defaults_equal_their_integers() {
        // drizzle-kit writes boolean-mode defaults as `false`; the macros as 0.
        let no_pks = HashSet::new();
        let mut kit = Column::new("users", "is_admin", "integer").not_null();
        kit.default = Some("false".into());
        let mut rust = Column::new("users", "is_admin", "INTEGER").not_null();
        rust.default = Some("0".into());
        assert!(columns_equivalent(&kit, &rust, &no_pks));
        rust.default = Some("1".into());
        assert!(!columns_equivalent(&kit, &rust, &no_pks));
        kit.default = Some("TRUE".into());
        assert!(columns_equivalent(&kit, &rust, &no_pks));
    }

    #[test]
    fn test_ddl_collection_push() {
        let mut ddl = SQLiteDDL::new();

        ddl.tables.push(Table::new("users"));
        ddl.columns.push(Column::new("users", "id", "integer"));
        ddl.columns.push(Column::new("users", "name", "text"));

        assert_eq!(ddl.tables.len(), 1);
        assert_eq!(ddl.columns.len(), 2);
        assert_eq!(ddl.columns.for_table("users").len(), 2);
    }

    #[test]
    fn test_ddl_to_entities() {
        let mut ddl = SQLiteDDL::new();
        ddl.tables.push(Table::new("users"));
        ddl.columns
            .push(Column::new("users", "id", "integer").not_null());

        let entities = ddl.to_entities();
        assert_eq!(entities.len(), 2);
    }

    #[test]
    fn test_diff_create() {
        let left = SQLiteDDL::new();
        let mut right = SQLiteDDL::new();
        right.tables.push(Table::new("users"));

        let diffs = diff_ddl(&left, &right);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].diff_type, DiffType::Create);
        assert_eq!(diffs[0].kind, EntityKind::Table);
    }

    #[test]
    fn test_diff_drop() {
        let mut left = SQLiteDDL::new();
        left.tables.push(Table::new("users"));
        let right = SQLiteDDL::new();

        let diffs = diff_ddl(&left, &right);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].diff_type, DiffType::Drop);
    }

    #[test]
    fn ordinal_position_is_ignored_in_column_equivalence() {
        let mut introspected = SQLiteDDL::new();
        introspected.tables.push(Table::new("t"));
        let mut col = Column::new("t", "name", "text").not_null();
        col.ordinal_position = Some(3);
        introspected.columns.push(col);

        let mut snapshot = SQLiteDDL::new();
        snapshot.tables.push(Table::new("t"));
        snapshot
            .columns
            .push(Column::new("t", "name", "TEXT").not_null());

        let diffs = diff_ddl(&introspected, &snapshot);
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");
    }

    #[test]
    fn integer_pk_not_null_mismatch_is_reconciled() {
        use crate::sqlite::ddl::PrimaryKey;

        // Introspected: PRAGMA reports notnull = 0 for INTEGER PRIMARY KEY
        let mut introspected = SQLiteDDL::new();
        introspected.tables.push(Table::new("t"));
        introspected.columns.push(Column::new("t", "id", "integer"));
        introspected.pks.push(PrimaryKey::from_strings(
            "t".to_string(),
            "t_pk".to_string(),
            vec!["id".to_string()],
        ));

        // Snapshot: macro marks PK fields NOT NULL
        let mut snapshot = SQLiteDDL::new();
        snapshot.tables.push(Table::new("t"));
        snapshot
            .columns
            .push(Column::new("t", "id", "INTEGER").not_null());
        snapshot.pks.push(PrimaryKey::from_strings(
            "t".to_string(),
            "t_pk".to_string(),
            vec!["id".to_string()],
        ));

        let diffs = diff_ddl(&introspected, &snapshot);
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");
    }

    #[test]
    fn default_literal_quoting_is_normalized() {
        for (left_default, right_default) in [
            ("'hello'", "hello"),
            ("\"hello\"", "'hello'"),
            ("'it''s'", "\"it's\""),
            ("(42)", "42"),
        ] {
            let mut left = SQLiteDDL::new();
            left.tables.push(Table::new("t"));
            left.columns
                .push(Column::new("t", "c", "text").default_value(left_default.to_string()));

            let mut right = SQLiteDDL::new();
            right.tables.push(Table::new("t"));
            right
                .columns
                .push(Column::new("t", "c", "text").default_value(right_default.to_string()));

            let diffs = diff_ddl(&left, &right);
            assert!(
                diffs.is_empty(),
                "{left_default:?} vs {right_default:?} should be equivalent: {diffs:#?}"
            );
        }

        // Different values must still diff.
        let mut left = SQLiteDDL::new();
        left.tables.push(Table::new("t"));
        left.columns
            .push(Column::new("t", "c", "text").default_value("'a'"));
        let mut right = SQLiteDDL::new();
        right.tables.push(Table::new("t"));
        right
            .columns
            .push(Column::new("t", "c", "text").default_value("'b'"));
        assert_eq!(diff_ddl(&left, &right).len(), 1);
    }

    #[test]
    fn generated_expression_parens_are_normalized() {
        use crate::sqlite::ddl::{Generated, GeneratedType};

        let make = |expr: &str| {
            let mut ddl = SQLiteDDL::new();
            ddl.tables.push(Table::new("t"));
            let mut col = Column::new("t", "g", "text");
            col.generated = Some(Generated {
                expression: expr.to_string().into(),
                gen_type: GeneratedType::Virtual,
            });
            ddl.columns.push(col);
            ddl
        };

        // Macro-produced `(expr)` vs introspected `expr`
        let diffs = diff_ddl(&make("(length(name))"), &make("length(name)"));
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");

        // Different expressions still diff
        assert_eq!(
            diff_ddl(&make("(length(name))"), &make("length(other)")).len(),
            1
        );
    }

    #[test]
    fn primary_keys_compare_by_column_set_not_name() {
        use crate::sqlite::ddl::PrimaryKey;

        let make = |name: &str, cols: Vec<&str>| {
            let mut ddl = SQLiteDDL::new();
            ddl.tables.push(Table::new("t"));
            ddl.columns
                .push(Column::new("t", "a", "integer").not_null());
            ddl.columns
                .push(Column::new("t", "b", "integer").not_null());
            ddl.pks.push(PrimaryKey::from_strings(
                "t".to_string(),
                name.to_string(),
                cols.into_iter().map(str::to_string).collect(),
            ));
            ddl
        };

        // Same column set, different name and order: equivalent
        let diffs = diff_ddl(
            &make("t_pk", vec!["a", "b"]),
            &make("custom", vec!["b", "a"]),
        );
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");

        // Different column set: alter
        assert_eq!(
            diff_ddl(&make("t_pk", vec!["a", "b"]), &make("t_pk", vec!["a"])).len(),
            1
        );
    }

    #[test]
    fn foreign_keys_compare_structurally_not_by_name() {
        let make = |name: &str| {
            let mut ddl = SQLiteDDL::new();
            ddl.tables.push(Table::new("child"));
            ddl.tables.push(Table::new("parent"));
            ddl.columns
                .push(Column::new("child", "parent_id", "integer").not_null());
            ddl.fks.push(ForeignKey::from_strings(
                "child".to_string(),
                name.to_string(),
                vec!["parent_id".to_string()],
                "parent".to_string(),
                vec!["id".to_string()],
            ));
            ddl
        };

        // Same structure, different names (introspected names are synthesized):
        // no churn — neither drop/create (structural key) nor alter (structural
        // equivalence).
        let diffs = diff_ddl(&make("fk_child_parent_id_parent_id_fk"), &make("my_fk"));
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");

        // Different action: alter (single diff, not drop+create)
        let mut with_cascade = make("a");
        with_cascade.fks.list_mut()[0].on_delete = Some("CASCADE".into());
        let diffs = diff_ddl(&make("b"), &with_cascade);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].diff_type, DiffType::Alter);
    }

    #[test]
    fn introspected_types_and_no_action_fks_match_macro_snapshots() {
        let mut introspected = SQLiteDDL::new();
        introspected.tables.push(Table::new("child"));
        introspected.tables.push(Table::new("parent"));
        introspected
            .columns
            .push(Column::new("child", "id", "integer").not_null());
        introspected
            .columns
            .push(Column::new("child", "parent_id", "integer").not_null());
        introspected.fks.push(
            ForeignKey::from_strings(
                "child".to_string(),
                "child_parent_id_fk".to_string(),
                vec!["parent_id".to_string()],
                "parent".to_string(),
                vec!["id".to_string()],
            )
            .on_delete("NO ACTION")
            .on_update("no action"),
        );

        let mut macro_snapshot = SQLiteDDL::new();
        macro_snapshot.tables.push(Table::new("child"));
        macro_snapshot.tables.push(Table::new("parent"));
        macro_snapshot
            .columns
            .push(Column::new("child", "id", "INTEGER").not_null());
        macro_snapshot
            .columns
            .push(Column::new("child", "parent_id", "INTEGER").not_null());
        macro_snapshot.fks.push(ForeignKey::from_strings(
            "child".to_string(),
            "child_parent_id_fk".to_string(),
            vec!["parent_id".to_string()],
            "parent".to_string(),
            vec!["id".to_string()],
        ));

        let diffs = diff_ddl(&introspected, &macro_snapshot);
        assert!(diffs.is_empty(), "unexpected diffs: {diffs:#?}");
    }
}
