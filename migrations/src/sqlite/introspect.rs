//! Reads an existing SQLite database's schema into DDL entities.
//!
//! Mirrors drizzle-kit's `introspect.ts`.

use super::ddl::{
    Column, ForeignKey, Index, IndexColumn, IndexOrigin, KeyColumn, PrimaryKey, SqliteEntity,
    Table, UniqueConstraint, View,
};
use super::ddl::{GeneratedType, ParsedGenerated};
use super::snapshot::SQLiteSnapshot;
use super::table_sql::{blank_comments, first_group, leading_identifiers, split_top_level};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Why an introspection failed.
#[derive(Debug, Clone)]
pub struct IntrospectError {
    /// What went wrong.
    pub message: String,
    /// The table being read, if any.
    pub table: Option<String>,
}

impl std::fmt::Display for IntrospectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(table) = &self.table {
            write!(f, "Introspection error for '{}': {}", table, self.message)
        } else {
            write!(f, "Introspection error: {}", self.message)
        }
    }
}

impl std::error::Error for IntrospectError {}

pub type IntrospectResult<T> = Result<T, IntrospectError>;

/// One column; a row of [`queries::COLUMNS_QUERY`].
#[derive(Debug, Clone)]
pub struct RawColumnInfo {
    pub table: String,
    /// Position in the table, from 0.
    pub cid: i32,
    pub name: String,
    pub column_type: String,
    pub not_null: bool,
    pub default_value: Option<String>,
    /// Position in the primary key, from 1; 0 for a column outside it.
    pub pk: i32,
    /// 0 for a normal column, 1 for a hidden one of a virtual table, 2 for a
    /// virtual generated column, 3 for a stored one.
    pub hidden: i32,
    pub sql: Option<String>,
}

/// One index; a row of [`queries::INDEXES_QUERY`].
#[derive(Debug, Clone)]
pub struct RawIndexInfo {
    pub table: String,
    pub name: String,
    pub unique: bool,
    pub origin: String, // 'c' for CREATE INDEX, 'u' for UNIQUE, 'pk' for PRIMARY KEY
    pub partial: bool,
}

/// One index column; a row of [`queries::INDEX_COLUMNS_QUERY`].
#[derive(Debug, Clone)]
pub struct RawIndexColumn {
    pub index_name: String,
    /// Position in the index, from 0.
    pub seqno: i32,
    /// Position in the table; -1 for the rowid, -2 for an expression.
    pub cid: i32,
    /// `None` for the rowid and for an expression.
    pub name: Option<String>,
    pub desc: bool,
    /// Collation.
    pub coll: String,
    /// `false` for a column that SQLite adds to the index by itself.
    pub key: bool,
}

/// One column pair of a foreign key; a row of [`queries::FOREIGN_KEYS_QUERY`].
#[derive(Debug, Clone)]
pub struct RawForeignKey {
    pub table: String,
    /// Number of the foreign key within its table.
    pub id: i32,
    /// Position of the column pair in the foreign key, from 0.
    pub seq: i32,
    pub to_table: String,
    pub from_column: String,
    pub to_column: String,
    pub on_update: String,
    pub on_delete: String,
    pub r#match: String,
}

/// One view; a row of [`queries::VIEWS_QUERY`].
#[derive(Debug, Clone)]
pub struct RawViewInfo {
    pub name: String,
    pub sql: String,
}

/// Every decoded catalog row of a database: the input to [`assemble_ddl`].
#[derive(Debug, Clone, Default)]
pub struct RawIntrospection {
    /// `(name, CREATE TABLE sql)`.
    pub tables: Vec<(String, Option<String>)>,
    pub columns: Vec<RawColumnInfo>,
    pub indexes: Vec<RawIndexInfo>,
    pub index_columns: Vec<RawIndexColumn>,
    pub foreign_keys: Vec<RawForeignKey>,
    pub views: Vec<RawViewInfo>,
    /// `(index name, CREATE INDEX sql)` rows from [`queries::INDEX_SQL_QUERY`].
    /// Recovers partial-index `WHERE` clauses and expression columns that the
    /// index PRAGMAs cannot express.
    pub index_sql: Vec<(String, String)>,
}

/// Turns the catalog rows into a [`SQLiteDDL`](super::SQLiteDDL).
#[must_use]
pub fn assemble_ddl(raw: RawIntrospection) -> super::SQLiteDDL {
    let table_sql_map: HashMap<String, String> = raw
        .tables
        .iter()
        .filter_map(|(name, sql)| sql.as_ref().map(|sql| (name.clone(), sql.clone())))
        .collect();

    // Each table's CREATE TABLE text, parsed once, for what the PRAGMAs do
    // not report: generated expressions, collations, CHECK constraints and
    // constraint names.
    let mut parsed_sql: HashMap<String, super::table_sql::ParsedTableSql> = table_sql_map
        .iter()
        .filter_map(|(table, sql)| {
            super::table_sql::parse_table_sql(sql).map(|parsed| (table.clone(), parsed))
        })
        .collect();
    let mut generated_columns = HashMap::<String, ParsedGenerated>::new();
    for (table, parsed) in &parsed_sql {
        generated_columns.extend(generated_from_parsed(table, parsed));
    }

    let (mut columns, primary_keys) = process_columns(&raw.columns, &generated_columns);
    for column in &mut columns {
        column.collate = parsed_sql
            .get(column.table.as_ref())
            .and_then(|parsed| {
                parsed
                    .columns
                    .iter()
                    .find(|parsed| parsed.name == column.name.as_ref())
            })
            .and_then(|parsed| parsed.collate.clone())
            .map(Into::into);
    }
    let index_sql_map: HashMap<String, String> = raw.index_sql.iter().cloned().collect();
    let indexes = process_indexes_with_sql(&raw.indexes, &raw.index_columns, &index_sql_map);
    let mut foreign_keys = process_foreign_keys(&raw.foreign_keys);
    let mut unique_constraints =
        process_unique_constraints_from_indexes(&raw.indexes, &raw.index_columns);
    // Keep explicit constraint names, which the PRAGMAs do not report.
    for unique in &mut unique_constraints {
        if let Some((name, _)) = parsed_sql.get(unique.table.as_ref()).and_then(|parsed| {
            parsed
                .uniques
                .iter()
                .find(|(_, columns)| same_columns(columns, &unique.columns))
        }) {
            // drizzle names every constraint it writes; one that carries
            // the default name was not given one.
            unique.name_explicit = unique.name.as_ref() != name.as_str();
            unique.name = name.clone().into();
        }
    }
    // The PRAGMA lists a table's foreign keys from the last to the first.
    for foreign_key in foreign_keys.iter_mut().rev() {
        let Some(parsed) = parsed_sql.get_mut(foreign_key.table.as_ref()) else {
            continue;
        };
        let written = parsed
            .foreign_keys
            .iter()
            .position(|written| same_columns(&written.columns, &foreign_key.columns));
        let Some(written) = written.map(|at| parsed.foreign_keys.remove(at)) else {
            continue;
        };
        foreign_key.initially_deferred = written.initially_deferred;
        if let Some(name) = written.name {
            foreign_key.name_explicit = foreign_key.name != name;
            foreign_key.name = name.into();
        }
    }

    let mut ddl = super::SQLiteDDL::new();
    for (table_name, table_sql) in raw.tables.clone() {
        let mut table = Table::new(table_name);
        if let Some(sql) = table_sql {
            let (strict, without_rowid) = parse_table_options(&sql);
            table.strict = strict;
            table.without_rowid = without_rowid;
        }
        ddl.tables.push(table);
    }
    for column in columns {
        ddl.columns.push(column);
    }
    for index in indexes {
        ddl.indexes.push(index);
    }
    for foreign_key in foreign_keys {
        ddl.fks.push(foreign_key);
    }
    for mut primary_key in primary_keys {
        if let Some(name) = parsed_sql
            .get(primary_key.table.as_ref())
            .and_then(|parsed| parsed.primary_key.as_ref())
        {
            primary_key.name_explicit = primary_key.name.as_ref() != name.as_str();
            primary_key.name = name.clone().into();
        }
        ddl.pks.push(primary_key);
    }
    for unique_constraint in unique_constraints {
        ddl.uniques.push(unique_constraint);
    }
    // CHECK constraints, with upstream's names for unnamed ones:
    // `<table>_check_<n>`, counting across all tables.
    let mut unnamed_checks = 0usize;
    for (table_name, _) in &raw.tables {
        let Some(parsed) = parsed_sql.get(table_name) else {
            continue;
        };
        for (name, value) in &parsed.checks {
            let name = name.clone().unwrap_or_else(|| {
                unnamed_checks += 1;
                format!("{table_name}_check_{unnamed_checks}")
            });
            ddl.checks.push(super::ddl::CheckConstraint::new(
                table_name.clone(),
                name,
                value.clone(),
            ));
        }
    }

    for raw_view in raw.views {
        let mut view = View::new(raw_view.name);
        if let Some(definition) = parse_view_sql(&raw_view.sql) {
            view.definition = Some(definition.into());
        } else {
            view.error = Some("Failed to parse view SQL".into());
        }
        ddl.views.push(view);
    }

    ddl
}

/// Whether two column lists name the same columns, in order.
fn same_columns<A: AsRef<str>, B: AsRef<str>>(left: &[A], right: &[B]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.as_ref() == b.as_ref())
}

fn generated_from_parsed(
    table: &str,
    parsed: &super::table_sql::ParsedTableSql,
) -> impl Iterator<Item = (String, ParsedGenerated)> {
    parsed
        .columns
        .iter()
        .filter_map(move |column| {
            column.generated.as_ref().map(|(expression, stored)| {
                (
                    format!("{table}:{}", column.name),
                    ParsedGenerated {
                        expression: expression.clone(),
                        gen_type: if *stored {
                            GeneratedType::Stored
                        } else {
                            GeneratedType::Virtual
                        },
                    },
                )
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Returns `false` for internal tables: `sqlite_*`, Cloudflare (`_cf_*`,
/// `d1_*`), Litestream (`_litestream_*`), libSQL (`libsql_*`), and the
/// default `__drizzle_migrations` tracking table.
#[must_use]
pub fn system_table_filter(name: &str) -> bool {
    !name.starts_with("sqlite_")
        && !name.starts_with("_cf_")
        && !name.starts_with("_litestream_")
        && !name.starts_with("libsql_")
        && !name.starts_with("d1_")
        && name != "__drizzle_migrations"
}

/// The entities of a database, with what went wrong while reading them.
#[derive(Debug, Clone, Default)]
pub struct IntrospectionResult {
    pub tables: Vec<Table>,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    pub primary_keys: Vec<PrimaryKey>,
    pub unique_constraints: Vec<UniqueConstraint>,
    pub views: Vec<View>,
    pub errors: Vec<IntrospectError>,
}

impl IntrospectionResult {
    /// Returns a new snapshot of the entities.
    #[must_use]
    pub fn to_snapshot(&self) -> SQLiteSnapshot {
        let mut snapshot = SQLiteSnapshot::new();

        for table in &self.tables {
            snapshot.add_entity(SqliteEntity::Table(table.clone()));
        }
        for column in &self.columns {
            snapshot.add_entity(SqliteEntity::Column(column.clone()));
        }
        for index in &self.indexes {
            snapshot.add_entity(SqliteEntity::Index(index.clone()));
        }
        for fk in &self.foreign_keys {
            snapshot.add_entity(SqliteEntity::ForeignKey(fk.clone()));
        }
        for pk in &self.primary_keys {
            snapshot.add_entity(SqliteEntity::PrimaryKey(pk.clone()));
        }
        for unique in &self.unique_constraints {
            snapshot.add_entity(SqliteEntity::UniqueConstraint(unique.clone()));
        }
        for view in &self.views {
            snapshot.add_entity(SqliteEntity::View(view.clone()));
        }

        snapshot
    }

    /// Returns `true` if [`errors`](Self::errors) is not empty.
    #[must_use]
    pub const fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// Converts column rows to [`Column`] and [`PrimaryKey`] entities.
///
/// The keys of `generated_columns` are `"table:column"`, as
/// [`parse_generated_columns_from_table_sql`] returns them. Collations are left
/// out, because the PRAGMAs do not report them; [`assemble_ddl`] adds them.
#[must_use]
pub fn process_columns<S: std::hash::BuildHasher>(
    raw_columns: &[RawColumnInfo],
    generated_columns: &std::collections::HashMap<String, super::ddl::ParsedGenerated, S>,
) -> (Vec<Column>, Vec<PrimaryKey>) {
    // Precompute AUTOINCREMENT columns once per table (avoids per-column regex compilation).
    let mut autoinc_by_table: HashMap<String, HashSet<String>> = HashMap::new();
    for c in raw_columns {
        if autoinc_by_table.contains_key(&c.table) {
            continue;
        }
        let Some(sql) = c.sql.as_deref() else {
            continue;
        };
        autoinc_by_table.insert(
            c.table.clone(),
            parse_autoincrement_columns_from_table_sql(sql),
        );
    }

    let columns: Vec<Column> = raw_columns
        .iter()
        // pragma_table_xinfo hidden values: 0 = normal, 1 = hidden (virtual
        // table implementation columns), 2 = VIRTUAL generated, 3 = STORED
        // generated. Generated columns are kept;
        // their Generated info is attached from the parsed CREATE TABLE SQL.
        .filter(|c| c.hidden != 1)
        .map(|c| {
            let key = format!("{}:{}", c.table, c.name);
            let generated = generated_columns.get(&key).map(|g| super::ddl::Generated {
                expression: g.expression.clone().into(),
                gen_type: g.gen_type,
            });

            let is_autoincrement = autoinc_by_table
                .get(&c.table)
                .is_some_and(|set| set.contains(&c.name));

            Column {
                table: c.table.clone().into(),
                name: c.name.clone().into(),
                sql_type: normalize_sql_type(&c.column_type).into(),
                not_null: c.not_null,
                autoincrement: if is_autoincrement { Some(true) } else { None },
                primary_key: None,
                unique: None,
                default: c.default_value.clone().map(std::convert::Into::into),
                generated,
                collate: None,
                ordinal_position: Some(c.cid),
            }
        })
        .collect();

    // Extract primary keys from raw columns. BTreeMap keeps the emitted PK
    // entity order deterministic; the `pk` value from pragma_table_xinfo is
    // the column's 1-based position within the PRIMARY KEY, so sorting by it
    // preserves the declared PK column order (which can differ from cid order
    // for composite keys like PRIMARY KEY(b, a)).
    let mut pk_map: BTreeMap<String, Vec<(i32, String)>> = BTreeMap::new();

    for c in raw_columns.iter().filter(|c| c.pk > 0) {
        pk_map
            .entry(c.table.clone())
            .or_default()
            .push((c.pk, c.name.clone()));
    }

    let primary_keys: Vec<PrimaryKey> = pk_map
        .into_iter()
        .map(|(table, mut cols)| {
            cols.sort_by_key(|(pk_pos, _)| *pk_pos);
            let name = super::ddl::name_for_pk(&table);
            PrimaryKey {
                table: table.into(),
                name: name.into(),
                name_explicit: false,
                columns: cols.into_iter().map(|(_, name)| name.into()).collect(),
            }
        })
        .collect();

    (columns, primary_keys)
}

fn normalize_sql_type(sql_type: &str) -> String {
    sql_type.to_lowercase()
}

/// Returns whether a `CREATE TABLE` statement has the options `STRICT` and
/// `WITHOUT ROWID`.
#[must_use]
pub fn parse_table_options(sql: &str) -> (bool, bool) {
    // Only after the columns: one of them can have the name `strict`.
    let Some((_, close)) = first_group(sql) else {
        return (false, false);
    };
    let upper = sql[close + 1..].to_uppercase();
    let tokens: Vec<&str> = upper
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|t| !t.is_empty())
        .collect();
    let strict = tokens.contains(&"STRICT");
    let without_rowid = tokens
        .windows(2)
        .any(|w| w[0] == "WITHOUT" && w[1] == "ROWID");
    (strict, without_rowid)
}

/// Returns true if the column definition is actually a table-level constraint
/// rather than a column definition we should parse.
fn is_table_level_constraint(upper: &str) -> bool {
    upper.starts_with("CONSTRAINT ")
        || upper.starts_with("PRIMARY ")
        || upper.starts_with("UNIQUE ")
        || upper.starts_with("CHECK ")
        || upper.starts_with("FOREIGN ")
}

/// The columns that a `CREATE TABLE` statement declares `AUTOINCREMENT`.
fn parse_autoincrement_columns_from_table_sql(sql: &str) -> HashSet<String> {
    let mut out = HashSet::new();

    let Some((open, close)) = first_group(sql) else {
        return out;
    };

    for item in split_top_level(&sql[open + 1..close]) {
        let upper = item.to_uppercase();
        if is_table_level_constraint(&upper) {
            continue;
        }

        if !upper.contains("AUTOINCREMENT") {
            continue;
        }
        if !(upper.contains("INTEGER") && upper.contains("PRIMARY") && upper.contains("KEY")) {
            continue;
        }

        if let Some(col_name) = leading_identifiers(item, 1).pop() {
            out.insert(col_name);
        }
    }

    out
}

/// What a `CREATE INDEX` statement says that the PRAGMAs do not.
#[derive(Debug, Clone, Default)]
pub struct ParsedIndexSql {
    /// Columns and expressions, in order.
    pub columns: Vec<IndexColumn>,
    /// The predicate as written, without `WHERE`.
    pub where_clause: Option<String>,
}

/// Reads an item of an index's column list.
fn parse_index_item(item: &str) -> IndexColumn {
    KeyColumn::parse(item).map_or_else(
        || IndexColumn::expression(item.trim().to_owned()),
        Into::into,
    )
}

/// Parse a `CREATE INDEX` statement (from `sqlite_master.sql`) to recover the
/// column list (including expression columns) and any partial-index WHERE
/// clause. This is a tolerant parser, not a full SQL parser.
#[must_use]
pub fn parse_index_sql(sql: &str) -> ParsedIndexSql {
    let mut parsed = ParsedIndexSql::default();
    // Comments can hold parentheses, commas or `WHERE`.
    let sql = blank_comments(sql);
    let sql = sql.as_str();

    let Some((open, close)) = first_group(sql) else {
        return parsed;
    };
    parsed.columns = split_top_level(&sql[open + 1..close])
        .into_iter()
        .map(parse_index_item)
        .collect();

    let tail = sql[close + 1..].trim();
    if let Some((keyword, clause)) = tail.split_at_checked(5)
        && keyword.eq_ignore_ascii_case("where")
        && !clause.starts_with(|c: char| c.is_alphanumeric() || c == '_')
    {
        let clause = clause.trim().trim_end_matches(';').trim();
        if !clause.is_empty() {
            parsed.where_clause = Some(clause.to_string());
        }
    }
    parsed
}

const fn quote_closer(open: char) -> char {
    match open {
        '[' => ']',
        other => other,
    }
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Converts index rows to [`Index`] entities.
///
/// This does not see partial-index WHERE clauses, expressions or
/// collations; prefer [`process_indexes_with_sql`] when the indexes' CREATE SQL
/// (from `sqlite_master`) is available.
#[must_use]
pub fn process_indexes<S: std::hash::BuildHasher>(
    raw_indexes: &[RawIndexInfo],
    index_columns: &[RawIndexColumn],
    _table_sql_map: &std::collections::HashMap<String, String, S>,
) -> Vec<Index> {
    let empty: HashMap<String, String> = HashMap::new();
    process_indexes_with_sql(raw_indexes, index_columns, &empty)
}

/// Converts index rows to [`Index`] entities, with what only the index's SQL
/// tells. `index_sql` has the `CREATE INDEX` text by index name:
///
/// - partial-index WHERE clauses (`pragma_index_list` only reports a flag)
/// - expressions (`pragma_index_xinfo` returns NULL names for them, and the
///   one of Turso their text)
/// - collations that are not the column's own
#[must_use]
pub fn process_indexes_with_sql<S: std::hash::BuildHasher>(
    raw_indexes: &[RawIndexInfo],
    index_columns: &[RawIndexColumn],
    index_sql_map: &std::collections::HashMap<String, String, S>,
) -> Vec<Index> {
    raw_indexes
        .iter()
        .filter(|idx| idx.origin == "c") // Only CREATE INDEX indexes
        .map(|idx| {
            let parsed = index_sql_map.get(&idx.name).map(|sql| parse_index_sql(sql));

            let mut key_columns: Vec<&RawIndexColumn> = index_columns
                .iter()
                .filter(|c| c.index_name == idx.name && c.key)
                .collect();
            key_columns.sort_by_key(|c| c.seqno);

            let mut columns = parsed
                .as_ref()
                .map(|parsed| parsed.columns.clone())
                .unwrap_or_default();
            if columns.is_empty() {
                columns = key_columns
                    .iter()
                    .filter_map(|c| {
                        let key = KeyColumn {
                            name: c.name.clone()?,
                            collate: None,
                            descending: c.desc,
                        };
                        Some(key.into())
                    })
                    .collect();
            } else {
                // The statement can have the table's name for a column in
                // another case.
                for (column, reported) in columns.iter_mut().zip(&key_columns) {
                    if let Some(name) = &reported.name
                        && let Some(mut key) = column.key_column()
                        && key.name.eq_ignore_ascii_case(name)
                    {
                        key.name.clone_from(name);
                        *column = key.into();
                    }
                }
            }

            let where_clause = if idx.partial {
                parsed
                    .as_ref()
                    .and_then(|p| p.where_clause.clone())
                    .map(std::convert::Into::into)
            } else {
                None
            };

            Index {
                table: idx.table.clone().into(),
                name: idx.name.clone().into(),
                columns,
                is_unique: idx.unique,
                where_clause,
                origin: IndexOrigin::Manual,
            }
        })
        .collect()
}

/// Finds the unique constraints among the index rows.
///
/// SQLite reports a `UNIQUE` constraint, of a column or of the table, as an index
/// with `origin == "u"`.
#[must_use]
pub fn process_unique_constraints_from_indexes(
    raw_indexes: &[RawIndexInfo],
    index_columns: &[RawIndexColumn],
) -> Vec<UniqueConstraint> {
    use std::borrow::Cow;

    raw_indexes
        .iter()
        .filter(|idx| idx.origin == "u")
        .filter_map(|idx| {
            let mut cols: Vec<(i32, Cow<'static, str>)> = index_columns
                .iter()
                .filter(|c| c.index_name == idx.name && c.key)
                .filter_map(|c| {
                    c.name
                        .as_ref()
                        .map(|name| (c.seqno, Cow::Owned(name.clone())))
                })
                .collect();

            cols.sort_by_key(|(seq, _)| *seq);
            let columns: Vec<Cow<'static, str>> = cols.into_iter().map(|(_, c)| c).collect();
            if columns.is_empty() {
                return None;
            }

            let columns_refs: Vec<&str> = columns.iter().map(std::convert::AsRef::as_ref).collect();
            let name = super::ddl::name_for_unique(&idx.table, &columns_refs);

            Some(UniqueConstraint {
                table: Cow::Owned(idx.table.clone()),
                name: Cow::Owned(name),
                name_explicit: false,
                columns: Cow::Owned(columns),
            })
        })
        .collect()
}

/// Converts foreign-key rows to [`ForeignKey`] entities.
#[must_use]
pub fn process_foreign_keys(raw_fks: &[RawForeignKey]) -> Vec<ForeignKey> {
    use std::borrow::Cow;

    // Group by table and id. BTreeMap keeps the emitted FK order (and thus
    // snapshot JSON and generated SQL) deterministic.
    let mut grouped: BTreeMap<(String, i32), Vec<&RawForeignKey>> = BTreeMap::new();

    for fk in raw_fks {
        grouped
            .entry((fk.table.clone(), fk.id))
            .or_default()
            .push(fk);
    }

    grouped
        .into_iter()
        .filter_map(|((table, _id), fks)| {
            let mut fks = fks;
            fks.sort_by_key(|f| f.seq);

            let first = fks.first()?;

            let columns: Vec<&str> = fks.iter().map(|f| f.from_column.as_str()).collect();
            let columns_to: Vec<&str> = fks.iter().map(|f| f.to_column.as_str()).collect();

            let name = super::ddl::name_for_fk(&table, &columns, &first.to_table, &columns_to);

            let columns_cow: Vec<Cow<'static, str>> = fks
                .iter()
                .map(|f| Cow::Owned(f.from_column.clone()))
                .collect();
            let columns_to_cow: Vec<Cow<'static, str>> = fks
                .iter()
                .map(|f| Cow::Owned(f.to_column.clone()))
                .collect();

            Some(ForeignKey {
                table: table.into(),
                name: name.into(),
                name_explicit: false,
                columns: Cow::Owned(columns_cow),
                table_to: first.to_table.clone().into(),
                columns_to: Cow::Owned(columns_to_cow),
                on_update: Some(first.on_update.clone().into()),
                on_delete: Some(first.on_delete.clone().into()),
                initially_deferred: false,
            })
        })
        .collect()
}

/// The catalog queries. The column order matches the fields of the
/// corresponding `Raw*` struct.
pub mod queries {
    /// `(name, CREATE TABLE sql)` of every table.
    pub const TABLES_QUERY: &str = r"
        SELECT name, sql
        FROM sqlite_master
        WHERE type = 'table'
          AND name != '__drizzle_migrations'
          AND name NOT LIKE '\_cf\_%' ESCAPE '\'
          AND name NOT LIKE '\_litestream\_%' ESCAPE '\'
          AND name NOT LIKE 'libsql\_%' ESCAPE '\'
          AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
          AND name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY name COLLATE NOCASE
    ";

    /// The columns of every table.
    pub const COLUMNS_QUERY: &str = r#"
        SELECT 
            m.name as "table", 
            p.cid as "cid",
            p.name as "name", 
            p.type as "columnType",
            p."notnull" as "notNull", 
            p.dflt_value as "defaultValue",
            p.pk as pk,
            p.hidden as hidden,
            m.sql
        FROM sqlite_master AS m 
            JOIN pragma_table_xinfo(m.name) AS p
        WHERE 
            m.type = 'table'
            AND m.tbl_name != '__drizzle_migrations' 
            AND m.tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY p.cid
    "#;

    /// Views.
    pub const VIEWS_QUERY: &str = r"
        SELECT name, sql
        FROM sqlite_master
        WHERE type = 'view'
          AND name != '__drizzle_migrations'
          AND name NOT LIKE '\_cf\_%' ESCAPE '\'
          AND name NOT LIKE '\_litestream\_%' ESCAPE '\'
          AND name NOT LIKE 'libsql\_%' ESCAPE '\'
          AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
          AND name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY name COLLATE NOCASE
    ";

    /// The columns of every view.
    pub const VIEW_COLUMNS_QUERY: &str = r#"
        SELECT
            m.name as "table",
            p.cid as "cid",
            p.name as "name",
            p.type as "columnType",
            p."notnull" as "notNull",
            p.dflt_value as "defaultValue",
            p.pk as pk,
            p.hidden as hidden,
            m.sql
        FROM sqlite_master AS m
            JOIN pragma_table_xinfo(m.name) AS p
        WHERE
            m.type = 'view'
            AND m.tbl_name != '__drizzle_migrations'
            AND m.tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY m.name, p.cid
    "#;

    /// Indexes.
    pub const INDEXES_QUERY: &str = r#"
        SELECT
            m.name AS "table",
            p.name,
            p."unique",
            p.origin,
            p.partial
        FROM sqlite_master AS m
            JOIN pragma_index_list(m.name) AS p
        WHERE m.type = 'table'
            AND m.tbl_name != '__drizzle_migrations'
            AND m.tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY m.name COLLATE NOCASE, p.seq
    "#;

    /// `(name, CREATE INDEX sql)` of every index that has SQL, which leaves out
    /// automatic ones (`sqlite_autoindex_*`). Input to
    /// [`process_indexes_with_sql`](super::process_indexes_with_sql).
    pub const INDEX_SQL_QUERY: &str = r"
        SELECT name, sql
        FROM sqlite_master
        WHERE type = 'index'
          AND sql IS NOT NULL
          AND tbl_name != '__drizzle_migrations'
          AND tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
          AND tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
          AND tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
          AND tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
          AND tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY name COLLATE NOCASE
    ";

    /// The columns of every index.
    pub const INDEX_COLUMNS_QUERY: &str = r#"
        SELECT
            indexes.name AS index_name,
            columns.seqno,
            columns.cid,
            columns.name,
            columns."desc",
            columns.coll,
            columns."key"
        FROM sqlite_master AS m
            JOIN pragma_index_list(m.name) AS indexes
            JOIN pragma_index_xinfo(indexes.name) AS columns
        WHERE m.type = 'table'
            AND m.tbl_name != '__drizzle_migrations'
            AND m.tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY m.name COLLATE NOCASE, indexes.seq, columns.seqno
    "#;

    /// Foreign keys.
    ///
    /// `REFERENCES parent` without a column list targets the parent's
    /// primary key, and the pragma reports its `to` as NULL (Turso: as an
    /// empty string); the key's `seq`-th column is then the parent's `seq`-th
    /// primary key column.
    pub const FOREIGN_KEYS_QUERY: &str = r#"
        SELECT
            m.name AS "table",
            p.id,
            p.seq,
            p."table" AS to_table,
            p."from" AS from_column,
            COALESCE(
                NULLIF(p."to", ''),
                (SELECT t.name FROM pragma_table_info(p."table") AS t WHERE t.pk = p.seq + 1)
            ) AS to_column,
            p.on_update,
            p.on_delete,
            p."match"
        FROM sqlite_master AS m
            JOIN pragma_foreign_key_list(m.name) AS p
        WHERE m.type = 'table'
            AND m.tbl_name != '__drizzle_migrations'
            AND m.tbl_name NOT LIKE '\_cf\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE '\_litestream\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'libsql\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'sqlite\_%' ESCAPE '\'
            AND m.tbl_name NOT LIKE 'd1\_%' ESCAPE '\'
        ORDER BY m.name COLLATE NOCASE, p.id, p.seq
    "#;
}

/// Returns the `SELECT` of a `CREATE VIEW` statement.
///
///
/// `None` when the statement has no `AS` outside quotes and parentheses.
#[must_use]
pub fn parse_view_sql(sql: &str) -> Option<String> {
    // Find `AS` with comments blanked out, then return the original text
    // after it.
    let blanked = blank_comments(sql);
    let bytes = blanked.as_bytes();
    let mut in_quote: Option<char> = None;
    let mut depth = 0i32;

    for (i, ch) in blanked.char_indices() {
        match (in_quote, ch) {
            (Some(q), _) if quote_closer(q) == ch => in_quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`' | '[') => in_quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, 'a' | 'A') if depth == 0 => {
                let end = i + 2;
                if end <= blanked.len()
                    && blanked[i..end].eq_ignore_ascii_case("as")
                    && (i == 0 || !is_ident_byte(bytes[i - 1]))
                    && (end == blanked.len() || !is_ident_byte(bytes[end]))
                {
                    let definition = sql[end..].trim().trim_end_matches(';').trim();
                    if definition.is_empty() {
                        return None;
                    }
                    return Some(definition.to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Finds the generated columns of a `CREATE TABLE` statement.
///
/// Returns a map keyed by `"table:column"` matching the key format used by `process_columns`.
/// Handles `col TYPE [GENERATED ALWAYS] AS (expr) [STORED|VIRTUAL]`, with
/// quoted names, comments and nested parentheses.
#[must_use]
pub fn parse_generated_columns_from_table_sql(
    table: &str,
    sql: &str,
) -> HashMap<String, ParsedGenerated> {
    super::table_sql::parse_table_sql(sql)
        .map(|parsed| generated_from_parsed(table, &parsed).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_table_filter() {
        assert!(!system_table_filter("sqlite_master"));
        assert!(!system_table_filter("__drizzle_migrations"));
        assert!(!system_table_filter("_cf_something"));
        assert!(system_table_filter("users"));
        assert!(system_table_filter("posts"));
    }

    #[test]
    fn test_parse_view_sql() {
        let sql = "CREATE VIEW active_users AS SELECT * FROM users WHERE active = 1";
        let definition = parse_view_sql(sql);
        assert_eq!(
            definition,
            Some("SELECT * FROM users WHERE active = 1".to_string())
        );

        // An `as` in a comment before the real one is not the definition's
        // start.
        let sql = "CREATE VIEW v /* as before */ AS SELECT 1 -- as after";
        assert_eq!(
            parse_view_sql(sql),
            Some("SELECT 1 -- as after".to_string())
        );
    }

    #[test]
    fn test_parse_autoincrement_columns_from_table_sql() {
        let sql = "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT)";
        let cols = parse_autoincrement_columns_from_table_sql(sql);
        assert!(cols.contains("id"));
        assert!(!cols.contains("name"));
    }

    #[test]
    fn test_parse_generated_columns_from_table_sql() {
        let sql = r#"
CREATE TABLE users (
  id INTEGER PRIMARY KEY,
  first TEXT,
  last TEXT,
  full TEXT GENERATED ALWAYS AS (first || ' ' || last) VIRTUAL,
  total INT GENERATED ALWAYS AS ((id + 1) * 2) STORED
);
"#;
        let map = parse_generated_columns_from_table_sql("users", sql);
        let full = map.get("users:full").expect("full generated");
        assert_eq!(full.gen_type, GeneratedType::Virtual);
        assert!(full.expression.contains("first"));

        let total = map.get("users:total").expect("total generated");
        assert_eq!(total.gen_type, GeneratedType::Stored);
        assert!(total.expression.contains("id"));
    }

    #[test]
    fn test_parse_table_options_ignores_body_content() {
        // Column named `strict` must not trigger the STRICT option.
        let sql = "CREATE TABLE t (strict TEXT, without_rowid INTEGER)";
        assert_eq!(parse_table_options(sql), (false, false));

        // String content in the body must not trigger options either.
        let sql = "CREATE TABLE t (note TEXT DEFAULT 'WITHOUT ROWID STRICT')";
        assert_eq!(parse_table_options(sql), (false, false));

        let sql = "CREATE TABLE t (id INTEGER) STRICT";
        assert_eq!(parse_table_options(sql), (true, false));

        let sql = "CREATE TABLE t (id INTEGER) WITHOUT ROWID";
        assert_eq!(parse_table_options(sql), (false, true));

        let sql = "CREATE TABLE t (id INTEGER) STRICT, WITHOUT ROWID;";
        assert_eq!(parse_table_options(sql), (true, true));

        let sql = "CREATE TABLE t (id INTEGER) WITHOUT ROWID, STRICT;";
        assert_eq!(parse_table_options(sql), (true, true));
    }

    #[test]
    fn index_columns_have_the_names_of_the_table() {
        let raw = RawIndexInfo {
            table: "users".to_string(),
            name: "users_idx".to_string(),
            unique: false,
            origin: "c".to_string(),
            partial: false,
        };
        let column = |seqno, name: &str| RawIndexColumn {
            index_name: "users_idx".to_string(),
            seqno,
            cid: seqno,
            name: Some(name.to_string()),
            desc: seqno == 1,
            coll: "BINARY".to_string(),
            key: true,
        };
        let raw_columns = [column(0, "email"), column(1, "age"), column(2, "Id + 1")];
        let sql = "CREATE INDEX users_idx ON users (EMAIL, Age DESC, Id + 1)".to_string();
        let sql = HashMap::from([("users_idx".to_string(), sql)]);
        let raw = [raw];
        assert_eq!(
            process_indexes_with_sql(&raw, &raw_columns, &sql)[0].columns,
            [
                IndexColumn::new("email"),
                IndexColumn::expression("\"age\" DESC"),
                IndexColumn::expression("Id + 1"),
            ]
        );
        assert_eq!(
            process_indexes_with_sql(&raw, &raw_columns[..2], &HashMap::new())[0].columns,
            [
                IndexColumn::new("email"),
                IndexColumn::expression("\"age\" DESC"),
            ]
        );
    }

    #[test]
    fn test_parse_index_sql_recovers_where_and_expressions() {
        let parsed =
            parse_index_sql("CREATE INDEX idx_c_positive ON multi_indexed(col_c) WHERE col_c > 0");
        assert_eq!(parsed.columns.len(), 1);
        assert_eq!(parsed.columns[0].value, "col_c");
        assert!(!parsed.columns[0].is_expression);
        assert_eq!(parsed.where_clause.as_deref(), Some("col_c > 0"));

        let parsed = parse_index_sql("CREATE UNIQUE INDEX i ON t(lower(email), name)");
        assert_eq!(parsed.columns.len(), 2);
        assert_eq!(parsed.columns[0].value, "lower(email)");
        assert!(parsed.columns[0].is_expression);
        assert_eq!(parsed.columns[1].value, "name");
        assert!(!parsed.columns[1].is_expression);
        assert!(parsed.where_clause.is_none());

        // A direction or collation other than the default is kept, as
        // `#[index(...)]` gives it.
        let parsed = parse_index_sql(
            "CREATE INDEX i ON t(`email` ASC, \"name\" COLLATE NOCASE ASC, age DESC)",
        );
        assert_eq!(
            parsed.columns,
            [
                IndexColumn::new("email"),
                IndexColumn::expression("\"name\" COLLATE NOCASE"),
                IndexColumn::expression("\"age\" DESC"),
            ]
        );

        // A name can have a comma, a parenthesis and characters of more
        // than one byte.
        let parsed = parse_index_sql(
            "CREATE INDEX \"é\" ON \"tä\" (\"a,b\", \"a(b\" DESC, lower(\"ö\")) WHERE \"é\" > 1;",
        );
        assert_eq!(
            parsed.columns,
            [
                IndexColumn::new("a,b"),
                IndexColumn::expression("\"a(b\" DESC"),
                IndexColumn::expression("lower(\"ö\")"),
            ]
        );
        assert_eq!(parsed.where_clause.as_deref(), Some("\"é\" > 1"));

        // WHERE inside a string literal in an expression must not be picked up.
        let parsed = parse_index_sql("CREATE INDEX i ON t(coalesce(kind, 'WHERE x'))");
        assert!(parsed.where_clause.is_none());
        assert_eq!(parsed.columns.len(), 1);
        assert!(parsed.columns[0].is_expression);

        // Nor inside a comment, which can also hold parentheses and commas.
        let parsed =
            parse_index_sql("CREATE INDEX i /* on (x) */ ON t(a, -- where, b\n c) -- where d > 0");
        assert!(parsed.where_clause.is_none(), "{:?}", parsed.where_clause);
        assert_eq!(parsed.columns.len(), 2);
        assert_eq!(parsed.columns[0].value, "a");
        assert_eq!(parsed.columns[1].value, "c");
    }

    #[test]
    fn test_process_columns_keeps_generated_columns() {
        let table_sql = "CREATE TABLE g (id INTEGER PRIMARY KEY, v TEXT GENERATED ALWAYS AS (id + 1) VIRTUAL, s TEXT GENERATED ALWAYS AS (id + 2) STORED)";
        let raw = vec![
            RawColumnInfo {
                table: "g".to_string(),
                cid: 0,
                name: "id".to_string(),
                column_type: "INTEGER".to_string(),
                not_null: false,
                default_value: None,
                pk: 1,
                hidden: 0,
                sql: Some(table_sql.to_string()),
            },
            RawColumnInfo {
                table: "g".to_string(),
                cid: 1,
                name: "v".to_string(),
                column_type: "TEXT".to_string(),
                not_null: false,
                default_value: None,
                pk: 0,
                hidden: 2, // VIRTUAL generated
                sql: Some(table_sql.to_string()),
            },
            RawColumnInfo {
                table: "g".to_string(),
                cid: 2,
                name: "s".to_string(),
                column_type: "TEXT".to_string(),
                not_null: false,
                default_value: None,
                pk: 0,
                hidden: 3, // STORED generated
                sql: Some(table_sql.to_string()),
            },
        ];

        let generated = parse_generated_columns_from_table_sql("g", table_sql);
        let (columns, _pks) = process_columns(&raw, &generated);

        assert_eq!(columns.len(), 3, "generated columns must be kept");
        let v = columns.iter().find(|c| c.name == "v").expect("v column");
        let v_generated = v.generated.as_ref().expect("v generated info");
        assert_eq!(v_generated.gen_type, GeneratedType::Virtual);
        assert_eq!(v_generated.expression, "id + 1");
        let s = columns.iter().find(|c| c.name == "s").expect("s column");
        let s_generated = s.generated.as_ref().expect("s generated info");
        assert_eq!(s_generated.gen_type, GeneratedType::Stored);
        assert_eq!(s_generated.expression, "id + 2");
    }

    #[test]
    fn test_composite_pk_columns_ordered_by_pk_position() {
        // PRIMARY KEY (b, a): cid order is a, b but pk positions are b=1, a=2.
        let raw = vec![
            RawColumnInfo {
                table: "t".to_string(),
                cid: 0,
                name: "a".to_string(),
                column_type: "INTEGER".to_string(),
                not_null: true,
                default_value: None,
                pk: 2,
                hidden: 0,
                sql: None,
            },
            RawColumnInfo {
                table: "t".to_string(),
                cid: 1,
                name: "b".to_string(),
                column_type: "INTEGER".to_string(),
                not_null: true,
                default_value: None,
                pk: 1,
                hidden: 0,
                sql: None,
            },
        ];
        let generated = HashMap::new();
        let (_cols, pks) = process_columns(&raw, &generated);
        assert_eq!(pks.len(), 1);
        let cols: Vec<&str> = pks[0].columns.iter().map(AsRef::as_ref).collect();
        assert_eq!(cols, vec!["b", "a"]);
    }

    #[test]
    fn test_parse_view_sql_is_quote_aware() {
        let sql = r#"CREATE VIEW "my as view" AS SELECT * FROM users"#;
        assert_eq!(parse_view_sql(sql), Some("SELECT * FROM users".to_string()));

        // Column-name list before AS is skipped over.
        let sql = "CREATE VIEW v(a, b) AS SELECT 1, 2";
        assert_eq!(parse_view_sql(sql), Some("SELECT 1, 2".to_string()));

        // `AS` must be a word, not a substring.
        let sql = "CREATE VIEW basics AS SELECT 1";
        assert_eq!(parse_view_sql(sql), Some("SELECT 1".to_string()));
    }

    #[test]
    fn set_based_metadata_queries_cover_all_tables_and_indexes() {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE parents(id INTEGER PRIMARY KEY);
                 CREATE TABLE children(
                    id INTEGER PRIMARY KEY,
                    parent_id INTEGER NOT NULL,
                    email TEXT UNIQUE,
                    FOREIGN KEY(parent_id) REFERENCES parents(id)
                 );
                 CREATE INDEX children_parent_idx ON children(parent_id);",
            )
            .expect("create schema");

        let index_count: i64 = connection
            .query_row(
                &format!("SELECT COUNT(*) FROM ({})", queries::INDEXES_QUERY),
                [],
                |row| row.get(0),
            )
            .expect("query all indexes");
        let indexed_column_count: i64 = connection
            .query_row(
                &format!("SELECT COUNT(*) FROM ({})", queries::INDEX_COLUMNS_QUERY),
                [],
                |row| row.get(0),
            )
            .expect("query all index columns");
        let foreign_key_count: i64 = connection
            .query_row(
                &format!("SELECT COUNT(*) FROM ({})", queries::FOREIGN_KEYS_QUERY),
                [],
                |row| row.get(0),
            )
            .expect("query all foreign keys");

        assert!(index_count >= 2);
        assert!(indexed_column_count >= 2);
        assert_eq!(foreign_key_count, 1);
    }
}
