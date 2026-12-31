//! Diffs two PostgreSQL DDL collections into migration statements.

use super::collection::{
    DiffType, EntityDiff, PostgresDDL, checks_equivalent, diff_ddl, foreign_keys_equivalent,
    indexes_equivalent, pks_equivalent, uniques_equivalent,
};
use super::statements::{Generator, JsonStatement};
use crate::generate::{ColumnRenameHint, RenameHints, TableRenameHint};
use crate::postgres::ddl::{
    CheckConstraint, ForeignKey, Index, IndexColumn, PostgresEntity, PrimaryKey, UniqueConstraint,
};
use crate::postgres::snapshot::PostgresSnapshot;
use crate::traits::EntityKind;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

/// Entity-level differences between two PostgreSQL schemas.
#[derive(Debug, Clone, Default)]
pub struct SchemaDiff {
    /// One entry per created, dropped, or altered entity.
    pub diffs: Vec<EntityDiff>,
}

impl SchemaDiff {
    /// Returns `true` if anything differs.
    #[must_use]
    pub const fn has_changes(&self) -> bool {
        !self.diffs.is_empty()
    }

    /// Returns `true` if nothing differs.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.diffs.is_empty()
    }

    /// The created entities.
    #[must_use]
    pub fn created(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Create)
            .collect()
    }

    /// The dropped entities.
    #[must_use]
    pub fn dropped(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Drop)
            .collect()
    }

    /// The altered entities.
    #[must_use]
    pub fn altered(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Alter)
            .collect()
    }

    /// The differences of one entity kind.
    #[must_use]
    pub fn by_kind(&self, kind: EntityKind) -> Vec<&EntityDiff> {
        self.diffs.iter().filter(|d| d.kind == kind).collect()
    }

    /// The created tables.
    #[must_use]
    pub fn created_tables(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Create && d.kind == EntityKind::Table)
            .collect()
    }

    /// The dropped tables.
    #[must_use]
    pub fn dropped_tables(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Drop && d.kind == EntityKind::Table)
            .collect()
    }

    /// The created schemas.
    #[must_use]
    pub fn created_schemas(&self) -> Vec<&EntityDiff> {
        self.diffs
            .iter()
            .filter(|d| d.diff_type == DiffType::Create && d.kind == EntityKind::Schema)
            .collect()
    }
}

/// Returns the entity-level differences between two PostgreSQL entity lists.
#[must_use]
pub fn diff_snapshots(prev_ddl: &[PostgresEntity], cur_ddl: &[PostgresEntity]) -> SchemaDiff {
    let left = PostgresDDL::from_entities(prev_ddl.to_vec());
    let right = PostgresDDL::from_entities(cur_ddl.to_vec());
    let diffs = diff_ddl(&left, &right);

    SchemaDiff { diffs }
}

/// Returns the entity-level differences between two DDL collections.
#[must_use]
pub fn diff_collections(prev: &PostgresDDL, cur: &PostgresDDL) -> SchemaDiff {
    SchemaDiff {
        diffs: diff_ddl(prev, cur),
    }
}

/// Returns the entity-level differences between two PostgreSQL snapshots.
#[must_use]
pub fn diff_full_snapshots(prev: &PostgresSnapshot, cur: &PostgresSnapshot) -> SchemaDiff {
    diff_snapshots(&prev.ddl, &cur.ddl)
}

/// A schema renamed from `from` to `to`.
#[derive(Debug, Clone)]
pub struct SchemaRename {
    pub from: String,
    pub to: String,
}

/// A table renamed from `from` to `to`.
#[derive(Debug, Clone)]
pub struct TableRename {
    pub schema: String,
    pub from: String,
    pub to: String,
}

/// A column of `table` renamed from `from` to `to`.
#[derive(Debug, Clone)]
pub struct ColumnRename {
    pub schema: String,
    pub table: String,
    pub from: String,
    pub to: String,
}

/// A migration's statements, with its warnings and renames.
#[derive(Debug, Clone, Default)]
pub struct MigrationDiff {
    /// The migration's SQL statements.
    pub sql_statements: Vec<String>,
    /// The renames, as [`prepare_migration_renames`] encodes them.
    pub renames: Vec<String>,
    pub warnings: Vec<String>,
    /// Implicitly named constraints and indexes that keep the name they
    /// already have in the database instead of the newly derived one (see
    /// [`PreservedName`]). The snapshot written for this migration should
    /// record the kept names.
    pub preserved_names: Vec<PreservedName>,
    /// The footprint of each statement, for a format 10 snapshot.
    pub(crate) footprints: Vec<super::footprint::Footprint>,
}

/// The kind of entity a [`PreservedName`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PreservedKind {
    /// Unique constraint.
    Unique,
    /// Check constraint.
    Check,
    /// Index.
    Index,
    /// Primary key.
    PrimaryKey,
    /// Foreign key.
    ForeignKey,
}

/// A constraint or index whose name was derived rather than chosen, kept
/// under the name the database already has.
///
/// After a rename (or any change to what a default name is derived from),
/// the schema derives a new name (`accounts_pkey`) for a constraint that is
/// otherwise unchanged (`users_pkey`). Like drizzle-kit, the migration keeps
/// the existing name rather than renaming or recreating the constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreservedName {
    /// Entity kind.
    pub kind: PreservedKind,
    /// Schema.
    pub schema: String,
    /// Table.
    pub table: String,
    /// The name the current schema derives.
    pub derived: String,
    /// The name kept, as the database has it.
    pub kept: String,
}

/// Computes the migration (diff plus SQL) between two PostgreSQL DDL states.
///
/// This guesses renames: a dropped and a created schema, table or column that
/// are otherwise identical count as one renamed.
/// [`diff_with`](crate::diff_with) never guesses.
#[must_use]
pub fn compute_migration(prev: &PostgresDDL, cur: &PostgresDDL) -> MigrationDiff {
    compute_migration_with_inference(prev, cur, true)
}

/// [`compute_migration`] with heuristic rename detection switched on or off.
///
/// With `infer_renames == false`, a dropped and a created schema, table, or
/// column stay a drop plus a create even when they are otherwise identical;
/// only renames already applied to `prev` (rename hints) survive.
#[must_use]
pub fn compute_migration_with_inference(
    prev: &PostgresDDL,
    cur: &PostgresDDL,
    infer_renames: bool,
) -> MigrationDiff {
    migrate(prev, cur, infer_renames, RenameHints::default())
}

/// [`compute_migration`] without heuristic rename detection, after the
/// `renames` that `prev` already has.
pub(crate) fn compute_migration_after(
    prev: &PostgresDDL,
    cur: &PostgresDDL,
    renames: RenameHints,
) -> MigrationDiff {
    migrate(prev, cur, false, renames)
}

/// Leaves out the columns of views, which only introspection lists: they
/// change with the definition.
fn drop_view_columns(ddl: &mut PostgresDDL) {
    let tables: HashSet<(String, String)> = ddl
        .tables
        .list()
        .iter()
        .map(|table| (table.schema.to_string(), table.name.to_string()))
        .collect();
    let columns = ddl.columns.list_mut();
    columns.retain(|c| tables.contains(&(c.schema.to_string(), c.table.to_string())));
}

fn migrate(
    prev: &PostgresDDL,
    cur: &PostgresDDL,
    infer_renames: bool,
    mut renames: RenameHints,
) -> MigrationDiff {
    // Schemas and tables first, so that columns are compared under the new
    // names.
    let mut prev_normalized = prev.clone();
    drop_view_columns(&mut prev_normalized);
    let mut schema_renames: Vec<SchemaRename> = Vec::new();
    let mut table_renames: Vec<TableRename> = Vec::new();
    let mut column_renames: Vec<ColumnRename> = Vec::new();
    let mut rename_statements: Vec<JsonStatement> = Vec::new();
    let mut warnings = Vec::new();

    if infer_renames {
        detect_and_apply_schema_renames(
            &mut prev_normalized,
            cur,
            &mut schema_renames,
            &mut rename_statements,
            &mut warnings,
        );
        detect_and_apply_table_renames(
            &mut prev_normalized,
            cur,
            &mut table_renames,
            &mut rename_statements,
            &mut warnings,
        );

        detect_and_apply_column_renames(
            &mut prev_normalized,
            cur,
            &mut column_renames,
            &mut rename_statements,
        );
    }

    for rename in &table_renames {
        renames.table_renames.push(TableRenameHint {
            schema: Some(rename.schema.clone()),
            from: rename.from.clone(),
            to: rename.to.clone(),
        });
    }
    for rename in &column_renames {
        renames.column_renames.push(ColumnRenameHint {
            schema: Some(rename.schema.clone()),
            table: rename.table.clone(),
            from: rename.from.clone(),
            to: rename.to.clone(),
        });
    }

    let mut cur_preserved = cur.clone();
    drop_view_columns(&mut cur_preserved);
    let preserved_names = preserve_entity_names(&prev_normalized, &mut cur_preserved);
    let cur = &cur_preserved;

    let schema_diff = diff_collections(&prev_normalized, cur);
    let generator = Generator::new();
    let (mut sql_statements, mut footprints) =
        Generator::statements_with_footprints(rename_statements, Some(prev), Some(cur));
    let generated = generator.generate_with_footprints(
        &schema_diff.diffs,
        Some(&prev_normalized),
        Some(cur),
        &renames,
    );
    sql_statements.extend(generated.sqls);
    footprints.extend(generated.footprints);
    warnings.extend(generated.warnings);
    collect_enum_removal_warnings(&mut warnings, &schema_diff);
    collect_new_enum_value_use_warnings(&mut warnings, &schema_diff, cur);
    collect_generated_recreate_warnings(&mut warnings, &schema_diff);
    collect_table_storage_warnings(&mut warnings, &schema_diff);

    MigrationDiff {
        sql_statements,
        renames: prepare_migration_renames(&schema_renames, &table_renames, &column_renames),
        warnings,
        preserved_names,
        footprints,
    }
}

fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn qualified_name(schema: &str, table: &str) -> String {
    if schema == "public" {
        quote_ident(table)
    } else {
        format!("{}.{}", quote_ident(schema), quote_ident(table))
    }
}

fn collect_enum_removal_warnings(warnings: &mut Vec<String>, schema_diff: &SchemaDiff) {
    for diff in schema_diff
        .diffs
        .iter()
        .filter(|diff| diff.diff_type == DiffType::Alter && diff.kind == EntityKind::Enum)
    {
        let (Some(PostgresEntity::Enum(old)), Some(PostgresEntity::Enum(new))) =
            (diff.left.as_ref(), diff.right.as_ref())
        else {
            continue;
        };

        for value in old
            .values
            .iter()
            .filter(|old_value| !new.values.iter().any(|new_value| new_value == *old_value))
        {
            warnings.push(format!(
                "PostgreSQL cannot drop enum value '{}.{}.{value}' in place; the migration recreates the enum type, and rows still holding the removed value will fail the conversion. Rewrite dependent data first.",
                old.schema, old.name
            ));
        }
    }
}

/// The table, name and SQL texts of what a migration creates, if it has texts.
fn created_expressions(entity: &PostgresEntity) -> Option<(String, Vec<&str>)> {
    let on = |kind: &str, name: &str, schema: &str, table: &str| {
        let table = qualified_name(schema, table);
        format!("{kind} {} on {table}", quote_ident(name))
    };
    let (name, texts): (_, Vec<Option<&str>>) = match entity {
        PostgresEntity::Column(column) => (
            format!(
                "Column {}.{}",
                qualified_name(&column.schema, &column.table),
                quote_ident(&column.name)
            ),
            vec![
                column.default.as_deref(),
                column.generated.as_ref().map(|g| &*g.expression),
            ],
        ),
        PostgresEntity::CheckConstraint(check) => (
            on("Check", &check.name, &check.schema, &check.table),
            vec![Some(&check.value)],
        ),
        PostgresEntity::Index(index) => {
            let keys = index.columns.iter().filter(|key| key.is_expression);
            let texts = keys.map(|key| Some(&*key.value));
            (
                on("Index", &index.name, &index.schema, &index.table),
                texts.chain([index.where_clause.as_deref()]).collect(),
            )
        }
        PostgresEntity::Policy(policy) => (
            on("Policy", &policy.name, &policy.schema, &policy.table),
            vec![policy.using.as_deref(), policy.with_check.as_deref()],
        ),
        PostgresEntity::View(view) => (
            format!("View {}", qualified_name(&view.schema, &view.name)),
            vec![view.definition.as_deref()],
        ),
        _ => return None,
    };
    Some((name, texts.into_iter().flatten().collect()))
}

/// Warn when something uses an enum value added in the same migration:
/// PostgreSQL rejects a value added by `ALTER TYPE ... ADD VALUE` until that
/// transaction commits ("unsafe use of new value"), and each migration runs in
/// one transaction.
fn collect_new_enum_value_use_warnings(
    warnings: &mut Vec<String>,
    schema_diff: &SchemaDiff,
    cur: &PostgresDDL,
) {
    for diff in &schema_diff.diffs {
        let (Some(PostgresEntity::Enum(old)), Some(PostgresEntity::Enum(new))) =
            (diff.left.as_ref(), diff.right.as_ref())
        else {
            continue;
        };
        // A recreated enum is a new type, which has no such limit.
        if !Generator::enum_values_are_pure_additions(&old.values, &new.values) {
            continue;
        }
        let added = new
            .values
            .iter()
            .filter(|value| !old.values.contains(value));
        let added: Vec<(&str, String)> = added
            .map(|value| (&**value, format!("'{}'", value.replace('\'', "''"))))
            .collect();
        if added.is_empty() {
            continue;
        }
        let has_enum = |schema: &str, table: &str| {
            let mut columns = cur.columns.for_table(schema, table).into_iter();
            columns.any(|column| Generator::column_is_enum(column, new))
        };

        let created = schema_diff.diffs.iter();
        let created = created.filter(|d| d.diff_type != DiffType::Drop);
        for entity in created.filter_map(|d| d.right.as_ref()) {
            let Some((name, texts)) = created_expressions(entity) else {
                continue;
            };
            // The same text can be a value of another type.
            let can_be_enum = match entity {
                PostgresEntity::Column(c) if c.generated.is_none() => {
                    Generator::column_is_enum(c, new)
                }
                PostgresEntity::Column(c) => has_enum(&c.schema, &c.table),
                PostgresEntity::CheckConstraint(c) => has_enum(&c.schema, &c.table),
                PostgresEntity::Index(i) => has_enum(&i.schema, &i.table),
                _ => false,
            } || texts.iter().any(|text| text.contains(&*new.name));
            // An array has its values without quotation marks of their own.
            let is_in_array = |text: &str, value: &str| {
                let items = text
                    .strip_prefix("'{")
                    .and_then(|rest| rest.split_once("}'"));
                items.is_some_and(|(items, _)| {
                    let mut items = items.split([',', '{', '}']);
                    items.any(|item| item.trim().trim_matches('"') == value)
                })
            };
            let used = added.iter().find(|(value, literal)| {
                can_be_enum
                    && (texts.iter()).any(|text| text.contains(literal) || is_in_array(text, value))
            });
            if let Some((value, _)) = used {
                warnings.push(format!(
                    "{name} uses enum value '{value}', which this migration adds to {}; PostgreSQL cannot use a new enum value in the transaction that adds it, so apply the ALTER TYPE ... ADD VALUE in an earlier migration.",
                    qualified_name(&new.schema, &new.name),
                ));
            }
        }
    }
}

fn collect_generated_recreate_warnings(warnings: &mut Vec<String>, schema_diff: &SchemaDiff) {
    for diff in schema_diff
        .diffs
        .iter()
        .filter(|diff| diff.diff_type == DiffType::Alter && diff.kind == EntityKind::Column)
    {
        let (Some(PostgresEntity::Column(old)), Some(PostgresEntity::Column(new))) =
            (diff.left.as_ref(), diff.right.as_ref())
        else {
            continue;
        };

        if old.generated.is_none() && new.generated.is_some() {
            warnings.push(format!(
                "Adding a generated expression to {}.{} drops and recreates the column; existing column data will be lost.",
                qualified_name(&new.schema, &new.table),
                quote_ident(&new.name)
            ));
        }
    }
}

fn collect_table_storage_warnings(warnings: &mut Vec<String>, schema_diff: &SchemaDiff) {
    for diff in schema_diff
        .diffs
        .iter()
        .filter(|diff| diff.diff_type == DiffType::Alter && diff.kind == EntityKind::Table)
    {
        let (Some(PostgresEntity::Table(old)), Some(PostgresEntity::Table(new))) =
            (diff.left.as_ref(), diff.right.as_ref())
        else {
            continue;
        };

        if old.is_temporary.unwrap_or(false) != new.is_temporary.unwrap_or(false) {
            warnings.push(format!(
                "PostgreSQL cannot alter temporary table status for {}; write a manual migration to recreate the table if needed.",
                qualified_name(&new.schema, &new.name)
            ));
        }

        if old.inherits.as_deref() != new.inherits.as_deref() {
            warnings.push(format!(
                "PostgreSQL table inheritance changes for {} are not emitted automatically; write a manual migration if needed.",
                qualified_name(&new.schema, &new.name)
            ));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TableColumnFingerprint {
    name: String,
    sql_type: String,
    not_null: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TableFingerprint {
    columns: Vec<TableColumnFingerprint>,
    pk_columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SchemaTableFingerprint {
    name: String,
    table: TableFingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SchemaFingerprint {
    tables: Vec<SchemaTableFingerprint>,
}

fn table_fingerprint(schema: &str, table: &str, ddl: &PostgresDDL) -> TableFingerprint {
    let mut columns: Vec<_> = ddl
        .columns
        .for_table(schema, table)
        .into_iter()
        .map(|c| TableColumnFingerprint {
            name: c.name.to_string(),
            // Normalized, so that `int4` and `INTEGER` count as the same type.
            sql_type: crate::postgres::collection::normalize_column_type_for_compare(c),
            not_null: c.not_null,
        })
        .collect();
    columns.sort();

    let pk_columns = ddl
        .pks
        .for_table(schema, table)
        .map_or_else(Vec::new, |pk| {
            pk.columns.iter().map(ToString::to_string).collect()
        });

    TableFingerprint {
        columns,
        pk_columns,
    }
}

fn schema_fingerprint(schema: &str, ddl: &PostgresDDL) -> SchemaFingerprint {
    let mut tables: Vec<_> = ddl
        .tables
        .list()
        .iter()
        .filter(|table| table.schema.as_ref() == schema)
        .map(|table| SchemaTableFingerprint {
            name: table.name.to_string(),
            table: table_fingerprint(schema, &table.name, ddl),
        })
        .collect();
    tables.sort();

    SchemaFingerprint { tables }
}

fn detect_and_apply_schema_renames(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    schema_renames: &mut Vec<SchemaRename>,
    rename_statements: &mut Vec<JsonStatement>,
    warnings: &mut Vec<String>,
) {
    // `public` always exists and is never renamed implicitly.
    let prev_schemas: Vec<String> = prev
        .schemas
        .list()
        .iter()
        .filter(|schema| schema.name != "public")
        .map(|schema| schema.name.to_string())
        .collect();
    let cur_schemas: Vec<String> = cur
        .schemas
        .list()
        .iter()
        .filter(|schema| schema.name != "public")
        .map(|schema| schema.name.to_string())
        .collect();

    let dropped: Vec<String> = prev_schemas
        .iter()
        .filter(|schema| !cur_schemas.contains(schema))
        .cloned()
        .collect();
    let created: Vec<String> = cur_schemas
        .iter()
        .filter(|schema| !prev_schemas.contains(schema))
        .cloned()
        .collect();

    let mut candidates: BTreeMap<SchemaFingerprint, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for from in dropped {
        candidates
            .entry(schema_fingerprint(&from, prev))
            .or_default()
            .0
            .push(from);
    }
    for to in created {
        candidates
            .entry(schema_fingerprint(&to, cur))
            .or_default()
            .1
            .push(to);
    }

    for (_, (mut dropped, mut created)) in candidates {
        if dropped.is_empty() || created.is_empty() {
            continue;
        }

        dropped.sort();
        created.sort();

        if dropped.len() == 1 && created.len() == 1 {
            let from = &dropped[0];
            let to = &created[0];
            let (Some(from_schema), Some(to_schema)) = (
                prev.schemas.one(from).cloned(),
                cur.schemas.one(to).cloned(),
            ) else {
                continue;
            };

            schema_renames.push(SchemaRename {
                from: from.clone(),
                to: to.clone(),
            });
            rename_statements.push(JsonStatement::RenameSchema {
                from: from_schema,
                to: to_schema,
            });
            apply_schema_rename(prev, from, to);
        } else {
            warnings.push(format!(
                "Ambiguous PostgreSQL schema rename candidates between dropped schemas [{}] and created schemas [{}]; no rename was inferred. Use DiffOptions::rename_schema(...) with diff_with or diff_schemas_with to provide an explicit rename hint.",
                dropped.join(", "),
                created.join(", ")
            ));
        }
    }
}

fn detect_and_apply_table_renames(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    table_renames: &mut Vec<TableRename>,
    rename_statements: &mut Vec<JsonStatement>,
    warnings: &mut Vec<String>,
) {
    let prev_tables: HashSet<(String, String)> = prev
        .tables
        .list()
        .iter()
        .map(|table| (table.schema.to_string(), table.name.to_string()))
        .collect();
    let cur_tables: HashSet<(String, String)> = cur
        .tables
        .list()
        .iter()
        .map(|table| (table.schema.to_string(), table.name.to_string()))
        .collect();

    let dropped: Vec<(String, String)> = prev_tables
        .iter()
        .filter(|table| !cur_tables.contains(*table))
        .cloned()
        .collect();
    let created: Vec<(String, String)> = cur_tables
        .iter()
        .filter(|table| !prev_tables.contains(*table))
        .cloned()
        .collect();

    let mut candidates: BTreeMap<(String, TableFingerprint), (Vec<String>, Vec<String>)> =
        BTreeMap::new();
    for (schema, from) in dropped {
        candidates
            .entry((schema.clone(), table_fingerprint(&schema, &from, prev)))
            .or_default()
            .0
            .push(from);
    }
    for (schema, to) in created {
        candidates
            .entry((schema.clone(), table_fingerprint(&schema, &to, cur)))
            .or_default()
            .1
            .push(to);
    }

    for ((schema, _), (mut dropped, mut created)) in candidates {
        if dropped.is_empty() || created.is_empty() {
            continue;
        }

        dropped.sort();
        created.sort();

        if dropped.len() == 1 && created.len() == 1 {
            let from = &dropped[0];
            let to = &created[0];
            table_renames.push(TableRename {
                schema: schema.clone(),
                from: from.clone(),
                to: to.clone(),
            });
            rename_statements.push(JsonStatement::RenameTable {
                schema: schema.clone(),
                from: from.clone(),
                to: to.clone(),
            });
            apply_table_rename(prev, &schema, from, to);
        } else {
            warnings.push(format!(
                "Ambiguous PostgreSQL table rename candidates in schema '{}' between dropped tables [{}] and created tables [{}]; no rename was inferred. Use DiffOptions::rename_table_in(...) with diff_with or diff_schemas_with to provide an explicit rename hint.",
                schema,
                dropped.join(", "),
                created.join(", ")
            ));
        }
    }
}

fn detect_and_apply_column_renames(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    out: &mut Vec<ColumnRename>,
    rename_statements: &mut Vec<JsonStatement>,
) {
    let common_tables: Vec<(String, String)> = prev
        .tables
        .list()
        .iter()
        .map(|t| (t.schema.to_string(), t.name.to_string()))
        .filter(|(schema, table)| cur.tables.one(schema, table).is_some())
        .collect();

    for (schema, table) in common_tables {
        let prev_cols = prev.columns.for_table(&schema, &table);
        let cur_cols = cur.columns.for_table(&schema, &table);

        let prev_names: HashSet<String> = prev_cols.iter().map(|c| c.name.to_string()).collect();
        let cur_names: HashSet<String> = cur_cols.iter().map(|c| c.name.to_string()).collect();

        let dropped: Vec<String> = prev_names.difference(&cur_names).cloned().collect();
        let created: Vec<String> = cur_names.difference(&prev_names).cloned().collect();

        if dropped.len() != 1 || created.len() != 1 {
            continue;
        }

        let from = &dropped[0];
        let to = &created[0];

        let prev_col = prev.columns.one(&schema, &table, from);
        let cur_col = cur.columns.one(&schema, &table, to);
        if let (Some(prev_col), Some(cur_col)) = (prev_col, cur_col) {
            let mut prev_cmp = prev_col.clone();
            prev_cmp.name.clone_from(&cur_col.name);
            // The spelling of the type and the default does not matter.
            if crate::postgres::collection::columns_equivalent(&prev_cmp, cur_col) {
                out.push(ColumnRename {
                    schema: schema.clone(),
                    table: table.clone(),
                    from: from.clone(),
                    to: to.clone(),
                });
                rename_statements.push(JsonStatement::RenameColumn {
                    from: Box::new(prev_col.clone()),
                    to: Box::new(cur_col.clone()),
                });
                apply_column_rename(prev, &schema, &table, from, to);
            }
        }
    }
}

/// Keeps the database's name for implicitly named constraints and indexes
/// whose definition did not change (drizzle-kit's `preserveEntityNames`).
///
/// For each entity in `prev` whose name was derived, if exactly one entity of
/// the same kind in `cur` also has a derived name and is otherwise identical,
/// that entity takes the old name: no rename, drop, or create is planned for
/// it. Check constraints have no `name_explicit` flag; one is treated as
/// derived when its name ends in `_check` or `_check<n>`, as the macros
/// derive them.
pub(crate) fn preserve_entity_names(
    prev: &PostgresDDL,
    cur: &mut PostgresDDL,
) -> Vec<PreservedName> {
    fn keep_names<T: Named>(prev: &[T], cur: &mut [T], preserved: &mut Vec<PreservedName>) {
        for old in prev {
            let is_taken = |all: &[T], name: &T| all.iter().any(|other| name.has_name_of(other));
            if !old.is_derived() || is_taken(cur, old) {
                continue;
            }
            let mut matches = cur.iter().enumerate().filter(|(_, new)| {
                let mut renamed = (*new).clone();
                *renamed.name_mut() = old.name().clone();
                new.is_derived() && renamed.is_same(old)
            });
            let (Some((index, new)), None) = (matches.next(), matches.next()) else {
                continue;
            };
            // Another one in the database is what `new` stands for.
            if is_taken(prev, new) {
                continue;
            }
            let derived = std::mem::replace(cur[index].name_mut(), old.name().clone());
            let (schema, table) = old.table();
            preserved.push(PreservedName {
                kind: T::KIND,
                schema: schema.to_string(),
                table: table.to_string(),
                derived: derived.into_owned(),
                kept: old.name().to_string(),
            });
        }
    }

    let mut preserved = Vec::new();
    keep_names(prev.uniques.list(), cur.uniques.list_mut(), &mut preserved);
    keep_names(prev.checks.list(), cur.checks.list_mut(), &mut preserved);
    keep_names(prev.indexes.list(), cur.indexes.list_mut(), &mut preserved);
    keep_names(prev.pks.list(), cur.pks.list_mut(), &mut preserved);
    keep_names(prev.fks.list(), cur.fks.list_mut(), &mut preserved);
    preserved
}

/// A constraint or index, whose name the schema can leave open.
trait Named: Clone {
    const KIND: PreservedKind;
    /// Whether another table of the schema can have one of the same name.
    const IS_TABLE_SCOPED: bool;

    /// The schema and name of its table.
    fn table(&self) -> (&str, &str);
    fn name(&self) -> &Cow<'static, str>;
    fn name_mut(&mut self) -> &mut Cow<'static, str>;
    /// Whether the schema left the name open.
    fn is_derived(&self) -> bool;
    /// Whether it has the same name and definition as `other`.
    fn is_same(&self, other: &Self) -> bool;

    /// Whether PostgreSQL has room for only one of the two names.
    fn has_name_of(&self, other: &Self) -> bool {
        let (schema, table) = self.table();
        let (other_schema, other_table) = other.table();
        schema == other_schema
            && (!Self::IS_TABLE_SCOPED || table == other_table)
            && self.name() == other.name()
    }
}

macro_rules! named {
    ($($entity:ident $kind:ident $is_table_scoped:literal
        |$this:ident| $is_derived:expr, $is_same:expr;)+) => {
        $(impl Named for $entity {
            const KIND: PreservedKind = PreservedKind::$kind;
            const IS_TABLE_SCOPED: bool = $is_table_scoped;

            fn table(&self) -> (&str, &str) {
                (&self.schema, &self.table)
            }

            fn name(&self) -> &Cow<'static, str> {
                &self.name
            }

            fn name_mut(&mut self) -> &mut Cow<'static, str> {
                &mut self.name
            }

            fn is_derived(&self) -> bool {
                let $this = self;
                $is_derived
            }

            fn is_same(&self, other: &Self) -> bool {
                $is_same(self, other)
            }
        })+
    };
}

named! {
    UniqueConstraint Unique false |it| !it.name_explicit, uniques_equivalent;
    // No flag tells it, but the macros derive names like `users_check1`.
    CheckConstraint Check true
        |it| it.name.trim_end_matches(|c: char| c.is_ascii_digit()).ends_with("_check"),
        checks_equivalent;
    Index Index false |it| !it.name_explicit, indexes_equivalent;
    PrimaryKey PrimaryKey false |it| !it.name_explicit, pks_equivalent;
    ForeignKey ForeignKey true |it| !it.name_explicit, foreign_keys_equivalent;
}

fn rewrite_cow(value: &mut Cow<'static, str>, from: &str, to: &str) {
    if value.as_ref() == from {
        *value = to.to_string().into();
    }
}

fn rewrite_optional_cow(value: &mut Option<Cow<'static, str>>, from: &str, to: &str) {
    if value.as_deref() == Some(from) {
        *value = Some(to.to_string().into());
    }
}

fn rewrite_schema_qualified_value(value: &mut Option<Cow<'static, str>>, from: &str, to: &str) {
    let Some(current) = value.as_deref() else {
        return;
    };
    let Some(rest) = current
        .strip_prefix(from)
        .and_then(|rest| rest.strip_prefix('.'))
    else {
        return;
    };
    *value = Some(format!("{to}.{rest}").into());
}

pub(crate) fn apply_schema_rename(ddl: &mut PostgresDDL, from: &str, to: &str) {
    for schema in ddl.schemas.list_mut() {
        rewrite_cow(&mut schema.name, from, to);
    }

    for table in ddl.tables.list_mut() {
        rewrite_cow(&mut table.schema, from, to);
        rewrite_schema_qualified_value(&mut table.inherits, from, to);
    }

    for column in ddl.columns.list_mut() {
        rewrite_cow(&mut column.schema, from, to);
        rewrite_optional_cow(&mut column.type_schema, from, to);
        if let Some(identity) = &mut column.identity {
            rewrite_optional_cow(&mut identity.schema, from, to);
        }
    }

    for index in ddl.indexes.list_mut() {
        rewrite_cow(&mut index.schema, from, to);
    }

    for fk in ddl.fks.list_mut() {
        rewrite_cow(&mut fk.schema, from, to);
        rewrite_cow(&mut fk.schema_to, from, to);
    }

    for pk in ddl.pks.list_mut() {
        rewrite_cow(&mut pk.schema, from, to);
    }

    for unique in ddl.uniques.list_mut() {
        rewrite_cow(&mut unique.schema, from, to);
    }

    for check in ddl.checks.list_mut() {
        rewrite_cow(&mut check.schema, from, to);
    }

    for policy in ddl.policies.list_mut() {
        rewrite_cow(&mut policy.schema, from, to);
    }

    for enum_ in ddl.enums.list_mut() {
        rewrite_cow(&mut enum_.schema, from, to);
    }

    for sequence in ddl.sequences.list_mut() {
        rewrite_cow(&mut sequence.schema, from, to);
    }

    for view in ddl.views.list_mut() {
        rewrite_cow(&mut view.schema, from, to);
    }
}

pub(crate) fn apply_table_rename(ddl: &mut PostgresDDL, schema: &str, from: &str, to: &str) {
    for table in ddl.tables.list_mut() {
        if table.schema.as_ref() == schema && table.name.as_ref() == from {
            table.name = to.to_string().into();
        }

        if table.schema.as_ref() == schema
            && let Some(inherits) = &mut table.inherits
        {
            if inherits.as_ref() == from {
                *inherits = to.to_string().into();
            } else if inherits.as_ref() == format!("{schema}.{from}") {
                *inherits = format!("{schema}.{to}").into();
            }
        }
    }

    for column in ddl
        .columns
        .list_mut()
        .iter_mut()
        .filter(|column| column.schema.as_ref() == schema && column.table.as_ref() == from)
    {
        column.table = to.to_string().into();
    }

    for pk in ddl
        .pks
        .list_mut()
        .iter_mut()
        .filter(|pk| pk.schema.as_ref() == schema && pk.table.as_ref() == from)
    {
        pk.table = to.to_string().into();
    }

    for unique in ddl
        .uniques
        .list_mut()
        .iter_mut()
        .filter(|unique| unique.schema.as_ref() == schema && unique.table.as_ref() == from)
    {
        unique.table = to.to_string().into();
    }

    for check in ddl
        .checks
        .list_mut()
        .iter_mut()
        .filter(|check| check.schema.as_ref() == schema && check.table.as_ref() == from)
    {
        check.table = to.to_string().into();
    }

    for index in ddl
        .indexes
        .list_mut()
        .iter_mut()
        .filter(|index| index.schema.as_ref() == schema && index.table.as_ref() == from)
    {
        index.table = to.to_string().into();
    }

    for policy in ddl
        .policies
        .list_mut()
        .iter_mut()
        .filter(|policy| policy.schema.as_ref() == schema && policy.table.as_ref() == from)
    {
        policy.table = to.to_string().into();
    }

    for fk in ddl.fks.list_mut() {
        if fk.schema.as_ref() == schema && fk.table.as_ref() == from {
            fk.table = to.to_string().into();
        }
        if fk.schema_to.as_ref() == schema && fk.table_to.as_ref() == from {
            fk.table_to = to.to_string().into();
        }
    }
}

pub(crate) fn apply_column_rename(
    ddl: &mut PostgresDDL,
    schema: &str,
    table: &str,
    from: &str,
    to: &str,
) {
    let to = to.to_string();
    for c in ddl.columns.list_mut().iter_mut() {
        if c.schema.as_ref() == schema && c.table.as_ref() == table && c.name.as_ref() == from {
            c.name = to.clone().into();
        }
    }

    for pk in ddl
        .pks
        .list_mut()
        .iter_mut()
        .filter(|p| p.schema.as_ref() == schema && p.table.as_ref() == table)
    {
        for col in pk.columns.to_mut().iter_mut() {
            if col.as_ref() == from {
                *col = to.clone().into();
            }
        }
    }

    for u in ddl
        .uniques
        .list_mut()
        .iter_mut()
        .filter(|u| u.schema.as_ref() == schema && u.table.as_ref() == table)
    {
        for col in u.columns.to_mut().iter_mut() {
            if col.as_ref() == from {
                *col = to.clone().into();
            }
        }
    }

    for fk in ddl.fks.list_mut().iter_mut() {
        if fk.schema.as_ref() == schema && fk.table.as_ref() == table {
            for col in fk.columns.to_mut().iter_mut() {
                if col.as_ref() == from {
                    *col = to.clone().into();
                }
            }
        }
        if fk.schema_to.as_ref() == schema && fk.table_to.as_ref() == table {
            for col in fk.columns_to.to_mut().iter_mut() {
                if col.as_ref() == from {
                    *col = to.clone().into();
                }
            }
        }
    }

    for idx in ddl
        .indexes
        .list_mut()
        .iter_mut()
        .filter(|i| i.schema.as_ref() == schema && i.table.as_ref() == table)
    {
        for col in &mut idx.columns {
            if let Some(mut key) = col.key_column()
                && key.name == from
            {
                key.name = to.clone();
                let renamed = IndexColumn::from(key);
                (col.value, col.is_expression) = (renamed.value, renamed.is_expression);
            }
        }
    }
}

/// Encodes renames as strings for a snapshot's `renames` list.
#[must_use]
pub fn prepare_migration_renames(
    schema_renames: &[SchemaRename],
    table_renames: &[TableRename],
    column_renames: &[ColumnRename],
) -> Vec<String> {
    let mut renames = Vec::new();

    for sr in schema_renames {
        renames.push(format!("schema:{}:{}", sr.from, sr.to));
    }

    for tr in table_renames {
        renames.push(format!(
            "table:{}.{}:{}.{}",
            tr.schema, tr.from, tr.schema, tr.to
        ));
    }

    for cr in column_renames {
        renames.push(format!(
            "column:{}.{}.{}:{}.{}.{}",
            cr.schema, cr.table, cr.from, cr.schema, cr.table, cr.to
        ));
    }

    renames
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postgres::collection::PostgresDDL;
    use crate::postgres::ddl::{
        CheckConstraint, Column, Enum, ForeignKey, Generated, GeneratedType, Index, IndexColumn,
        Policy, Schema, Table,
    };

    fn postgres_table_with_id(schema: &str, table: &str) -> PostgresDDL {
        let mut ddl = PostgresDDL::new();
        ddl.schemas.push(Schema::new(schema.to_string()));
        ddl.tables
            .push(Table::new(schema.to_string(), table.to_string()));
        ddl.columns
            .push(Column::new(schema.to_string(), table.to_string(), "id", "integer").not_null());
        ddl
    }

    #[test]
    fn test_empty_diff() {
        let prev = Vec::new();
        let cur = Vec::new();

        let diff = diff_snapshots(&prev, &cur);
        assert!(!diff.has_changes());
    }

    #[test]
    fn public_schema_is_never_created_or_dropped() {
        let mut cur = postgres_table_with_id("public", "users");
        let statements = compute_migration(&PostgresDDL::new(), &cur).sql_statements;
        assert!(
            statements.iter().all(|s| !s.contains("SCHEMA")),
            "{statements:#?}"
        );

        // Dropping the last `public` table (an older snapshot may still
        // carry a `public` schema entity) leaves the schema alone.
        cur.schemas.push(Schema::new("keep"));
        let mut next = PostgresDDL::new();
        next.schemas.push(Schema::new("keep"));
        let statements = compute_migration(&cur, &next).sql_statements;
        assert_eq!(statements, ["DROP TABLE \"users\";"]);
    }

    #[test]
    fn test_schema_creation() {
        let prev = Vec::new();
        let cur = vec![PostgresEntity::Schema(Schema::new("myschema"))];

        let diff = diff_snapshots(&prev, &cur);
        assert!(diff.has_changes());
        assert_eq!(diff.created_schemas().len(), 1);
    }

    #[test]
    fn test_table_creation() {
        let prev = Vec::new();
        let cur = vec![
            PostgresEntity::Schema(Schema::new("public")),
            PostgresEntity::Table(Table {
                schema: "public".into(),
                name: "users".into(),
                is_unlogged: None,
                is_temporary: None,
                inherits: None,
                tablespace: None,
                is_rls_enabled: None,
                comment: None,
            }),
            PostgresEntity::Column(Column {
                schema: "public".into(),
                table: "users".into(),
                name: "id".into(),
                sql_type: "integer".into(),
                type_schema: None,
                not_null: true,
                default: None,
                generated: None,
                identity: None,
                dimensions: None,
                comment: None,
                collate: None,
                ordinal_position: None,
            }),
        ];

        let diff = diff_snapshots(&prev, &cur);
        assert!(diff.has_changes());
        assert_eq!(diff.created_tables().len(), 1);
    }

    #[test]
    fn pure_table_rename_emits_single_rename_statement() {
        let prev = postgres_table_with_id("public", "users");
        let cur = postgres_table_with_id("public", "accounts");

        let migration = compute_migration(&prev, &cur);

        assert_eq!(
            migration.sql_statements,
            vec!["ALTER TABLE \"users\" RENAME TO \"accounts\";"]
        );
        assert!(
            !migration
                .sql_statements
                .iter()
                .any(|statement| statement.starts_with("DROP TABLE"))
        );
    }

    #[test]
    fn table_rename_rewrites_indexes_foreign_keys_and_policies() {
        let mut prev = postgres_table_with_id("public", "users");
        prev.tables.push(Table::new("public", "posts"));
        prev.columns
            .push(Column::new("public", "posts", "id", "integer").not_null());
        prev.columns
            .push(Column::new("public", "posts", "user_id", "integer"));
        prev.indexes.push(Index::new(
            "public",
            "users",
            "idx_users_id",
            vec![IndexColumn::new("id")],
        ));
        prev.fks.push(ForeignKey::from_strings(
            "public".to_string(),
            "posts".to_string(),
            "fk_posts_user".to_string(),
            vec!["user_id".to_string()],
            "public".to_string(),
            "users".to_string(),
            vec!["id".to_string()],
        ));
        prev.policies
            .push(Policy::new("public", "users", "users_policy"));

        let mut cur = postgres_table_with_id("public", "accounts");
        cur.tables.push(Table::new("public", "posts"));
        cur.columns
            .push(Column::new("public", "posts", "id", "integer").not_null());
        cur.columns
            .push(Column::new("public", "posts", "user_id", "integer"));
        cur.indexes.push(Index::new(
            "public",
            "accounts",
            "idx_users_id",
            vec![IndexColumn::new("id")],
        ));
        cur.fks.push(ForeignKey::from_strings(
            "public".to_string(),
            "posts".to_string(),
            "fk_posts_user".to_string(),
            vec!["user_id".to_string()],
            "public".to_string(),
            "accounts".to_string(),
            vec!["id".to_string()],
        ));
        cur.policies
            .push(Policy::new("public", "accounts", "users_policy"));

        let migration = compute_migration(&prev, &cur);

        assert_eq!(
            migration.sql_statements,
            vec!["ALTER TABLE \"users\" RENAME TO \"accounts\";"]
        );
    }

    #[test]
    fn ambiguous_table_rename_does_not_guess_and_warns() {
        let mut prev = postgres_table_with_id("public", "users");
        let mut admins = postgres_table_with_id("public", "admins");
        admins.schemas.list_mut().clear();
        prev.tables.list_mut().append(admins.tables.list_mut());
        prev.columns.list_mut().append(admins.columns.list_mut());

        let cur = postgres_table_with_id("public", "accounts");

        let migration = compute_migration(&prev, &cur);

        assert!(
            migration.warnings.iter().any(|warning| warning
                .contains("Ambiguous PostgreSQL table rename candidates")
                && warning.contains("rename_table_in")),
            "expected ambiguous rename warning, got {:?}",
            migration.warnings
        );
        assert!(
            !migration
                .sql_statements
                .iter()
                .any(|statement| statement.contains("RENAME TO"))
        );
    }

    #[test]
    fn schema_rename_rekeys_tables_under_schema() {
        let prev = postgres_table_with_id("old_schema", "users");
        let cur = postgres_table_with_id("new_schema", "users");

        let migration = compute_migration(&prev, &cur);

        assert_eq!(
            migration.sql_statements,
            vec!["ALTER SCHEMA \"old_schema\" RENAME TO \"new_schema\";"]
        );
        assert!(
            !migration
                .sql_statements
                .iter()
                .any(|statement| statement.starts_with("DROP TABLE")
                    || statement.starts_with("CREATE TABLE"))
        );
    }

    #[test]
    fn column_rename_detected_across_type_and_default_spellings() {
        // Introspected side: udt names + cast defaults. Schema side:
        // canonical spellings. The rename must still be detected instead of
        // degrading to DROP + ADD.
        let mut prev = PostgresDDL::new();
        prev.tables.push(Table::new("public", "users"));
        let mut old_col = Column::new("public", "users", "full_name", "varchar(255)");
        old_col.default = Some("'anon'::character varying".into());
        prev.columns.push(old_col);

        let mut cur = PostgresDDL::new();
        cur.tables.push(Table::new("public", "users"));
        let mut new_col = Column::new("public", "users", "display_name", "character varying(255)");
        new_col.default = Some("'anon'".into());
        cur.columns.push(new_col);

        let migration = compute_migration(&prev, &cur);
        assert_eq!(
            migration.sql_statements,
            vec![
                "ALTER TABLE \"users\" RENAME COLUMN \"full_name\" TO \"display_name\";"
                    .to_string()
            ]
        );
    }

    #[test]
    fn table_rename_detected_across_type_alias_fingerprints() {
        // int4 vs INTEGER fingerprints must match for rename detection.
        let mut prev = PostgresDDL::new();
        prev.schemas.push(Schema::new("public"));
        prev.tables.push(Table::new("public", "users"));
        prev.columns
            .push(Column::new("public", "users", "id", "int4").not_null());

        let mut cur = PostgresDDL::new();
        cur.schemas.push(Schema::new("public"));
        cur.tables.push(Table::new("public", "accounts"));
        cur.columns
            .push(Column::new("public", "accounts", "id", "INTEGER").not_null());

        let migration = compute_migration(&prev, &cur);
        assert_eq!(
            migration.sql_statements,
            vec!["ALTER TABLE \"users\" RENAME TO \"accounts\";".to_string()]
        );
    }

    #[test]
    fn test_column_not_null_change_generates_sql() {
        // Test that changing nullable to not null generates ALTER COLUMN SQL
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        prev_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "email".into(),
            sql_type: "text".into(),
            type_schema: None,
            not_null: false, // nullable
            default: None,
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let mut cur_ddl = PostgresDDL::new();
        cur_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        cur_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "email".into(),
            sql_type: "text".into(),
            type_schema: None,
            not_null: true, // not null
            default: None,
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let migration = compute_migration(&prev_ddl, &cur_ddl);

        // Should have generated SQL statements
        assert!(
            !migration.sql_statements.is_empty(),
            "Should generate SQL statements"
        );

        // Check the SQL contains ALTER COLUMN SET NOT NULL
        assert_eq!(migration.sql_statements.len(), 1);
        assert_eq!(
            migration.sql_statements[0],
            "ALTER TABLE \"users\" ALTER COLUMN \"email\" SET NOT NULL;"
        );
    }

    #[test]
    fn test_column_type_change_generates_sql() {
        // Test that changing column type generates ALTER COLUMN SQL
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        prev_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "age".into(),
            sql_type: "text".into(), // text
            type_schema: None,
            not_null: false,
            default: None,
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let mut cur_ddl = PostgresDDL::new();
        cur_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        cur_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "age".into(),
            sql_type: "integer".into(), // integer
            type_schema: None,
            not_null: false,
            default: None,
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let migration = compute_migration(&prev_ddl, &cur_ddl);

        // Should have generated SQL statements
        assert!(
            !migration.sql_statements.is_empty(),
            "Should generate SQL statements"
        );

        // Check the SQL contains ALTER COLUMN SET DATA TYPE with USING cast
        assert_eq!(migration.sql_statements.len(), 1);
        assert_eq!(
            migration.sql_statements[0],
            "ALTER TABLE \"users\" ALTER COLUMN \"age\" SET DATA TYPE integer USING \"age\"::integer;"
        );
    }

    #[test]
    fn test_column_default_change_generates_sql() {
        // Test that changing column default generates ALTER COLUMN SQL
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        prev_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "status".into(),
            sql_type: "text".into(),
            type_schema: None,
            not_null: false,
            default: None, // no default
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let mut cur_ddl = PostgresDDL::new();
        cur_ddl.tables.push(Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        });
        cur_ddl.columns.push(Column {
            schema: "public".into(),
            table: "users".into(),
            name: "status".into(),
            sql_type: "text".into(),
            type_schema: None,
            not_null: false,
            default: Some("'active'".into()), // has default
            generated: None,
            identity: None,
            dimensions: None,
            comment: None,
            collate: None,
            ordinal_position: None,
        });

        let migration = compute_migration(&prev_ddl, &cur_ddl);

        // Should have generated SQL statements
        assert!(
            !migration.sql_statements.is_empty(),
            "Should generate SQL statements"
        );

        // Check the SQL contains ALTER COLUMN SET DEFAULT
        assert_eq!(migration.sql_statements.len(), 1);
        assert_eq!(
            migration.sql_statements[0],
            "ALTER TABLE \"users\" ALTER COLUMN \"status\" SET DEFAULT 'active';"
        );
    }

    #[test]
    fn default_using_a_newly_added_enum_value_emits_warning() {
        let mut prev_ddl = postgres_table_with_id("public", "users");
        prev_ddl.enums.push(Enum::from_strings(
            "public".to_string(),
            "mood".to_string(),
            vec!["a".to_string(), "b".to_string()],
        ));
        let mut mood = Column::new("public", "users", "mood", "mood");
        mood.type_schema = Some("public".into());
        prev_ddl.columns.push(mood);

        let mut cur_ddl = prev_ddl.clone();
        cur_ddl.enums.list_mut()[0].values.to_mut().push("c".into());
        cur_ddl.columns.list_mut()[1].default = Some("'c'".into());

        let migration = compute_migration(&prev_ddl, &cur_ddl);
        assert!(
            migration
                .warnings
                .iter()
                .any(|warning| warning.contains("uses enum value 'c'")),
            "{:?}",
            migration.warnings
        );

        // The same goes for an expression.
        let mut with_check = cur_ddl.clone();
        with_check.columns.list_mut()[1].default = None;
        with_check.checks.push(CheckConstraint::new(
            "public",
            "users",
            "no_c",
            "mood <> 'c'",
        ));
        let migration = compute_migration(&prev_ddl, &with_check);
        assert_eq!(migration.warnings.len(), 1, "{:?}", migration.warnings);
        assert!(migration.warnings[0].starts_with("Check \"no_c\" on \"users\" uses"));

        // A default on an existing value is fine.
        cur_ddl.columns.list_mut()[1].default = Some("'a'".into());
        let migration = compute_migration(&prev_ddl, &cur_ddl);
        assert!(migration.warnings.is_empty(), "{:?}", migration.warnings);
    }

    #[test]
    fn enum_value_removal_emits_warning() {
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.enums.push(Enum::from_strings(
            "public".to_string(),
            "status".to_string(),
            vec!["active".to_string(), "archived".to_string()],
        ));

        let mut cur_ddl = PostgresDDL::new();
        cur_ddl.enums.push(Enum::from_strings(
            "public".to_string(),
            "status".to_string(),
            vec!["active".to_string()],
        ));

        let migration = compute_migration(&prev_ddl, &cur_ddl);
        assert!(
            migration
                .warnings
                .iter()
                .any(|warning| warning.contains("cannot drop enum value")),
            "expected enum removal warning, got {:?}",
            migration.warnings
        );
        // The removal is handled by recreating the type; each command is its
        // own statement so drivers can run them through prepared statements.
        let drop_pos = migration
            .sql_statements
            .iter()
            .position(|statement| statement == "DROP TYPE \"status\";");
        let create_pos = migration
            .sql_statements
            .iter()
            .position(|statement| statement == "CREATE TYPE \"status\" AS ENUM ('active');");
        match (drop_pos, create_pos) {
            (Some(drop), Some(create)) => assert!(
                drop < create,
                "DROP TYPE must precede CREATE TYPE, got {:?}",
                migration.sql_statements
            ),
            _ => panic!(
                "expected enum recreate statements, got {:?}",
                migration.sql_statements
            ),
        }
    }

    #[test]
    fn enum_mid_list_addition_uses_before_clause() {
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.enums.push(Enum::from_strings(
            "public".to_string(),
            "status".to_string(),
            vec!["active".to_string(), "archived".to_string()],
        ));

        let mut cur_ddl = PostgresDDL::new();
        cur_ddl.enums.push(Enum::from_strings(
            "public".to_string(),
            "status".to_string(),
            vec![
                "active".to_string(),
                "pending".to_string(),
                "archived".to_string(),
            ],
        ));

        let migration = compute_migration(&prev_ddl, &cur_ddl);
        assert_eq!(
            migration.sql_statements,
            vec!["ALTER TYPE \"status\" ADD VALUE 'pending' BEFORE 'archived';"]
        );
    }

    #[test]
    fn adding_generated_expression_emits_data_loss_warning() {
        let mut prev_ddl = PostgresDDL::new();
        prev_ddl.tables.push(Table::new("public", "users"));
        prev_ddl
            .columns
            .push(Column::new("public", "users", "name_len", "integer"));

        let mut cur_ddl = prev_ddl.clone();
        cur_ddl.columns.entities.clear();
        let mut generated = Column::new("public", "users", "name_len", "integer");
        generated.generated = Some(Generated {
            expression: "length(name)".into(),
            gen_type: GeneratedType::Stored,
        });
        cur_ddl.columns.push(generated);

        let migration = compute_migration(&prev_ddl, &cur_ddl);
        assert!(
            migration
                .warnings
                .iter()
                .any(|warning| warning.contains("drops and recreates the column")),
            "expected generated column recreation warning, got {:?}",
            migration.warnings
        );
    }
}
