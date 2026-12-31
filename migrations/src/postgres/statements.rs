//! PostgreSQL migration statements and their SQL rendering.

use super::collection::{
    DiffType, EntityDiff, PostgresDDL, normalize_expression, same_type_and_collation,
};
use super::ddl::{
    CheckConstraint, Column, Enum, ForeignKey, GeneratedType, Index, Policy, PostgresEntity,
    PrimaryKey, Role, Schema, Sequence, Table, TableSQL, UniqueConstraint, View,
};
use super::dependents::{Changes, order_views};
use super::footprint::{ConstraintKind, Footprint, KitStatement, check_columns};
use super::grammar::PgTypeCategory;
use crate::RenameHints;
use crate::traits::EntityKind;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// The line that separates statements in `migration.sql`.
pub const BREAKPOINT: &str = "--> statement-breakpoint";

#[derive(Debug, Clone)]
struct CreateTableOrder {
    ordered: Vec<String>,
    cycle_tables: HashSet<String>,
}

/// One PostgreSQL migration operation, serialized with a snake_case `type`
/// tag (drizzle-kit's statement format).
///
/// [`Generator`] renders these to SQL. For a `Recreate*` variant that is the
/// creation only: what was there before is dropped earlier in the migration.
#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JsonStatement {
    CreateTable {
        table: RichTable,
    },
    DropTable {
        table: Table,
        #[serde(rename = "key")]
        table_key: String,
    },
    RenameTable {
        schema: String,
        from: String,
        to: String,
    },
    AddColumn {
        column: Box<Column>,
        /// Whether the column gets an inline `PRIMARY KEY`.
        #[serde(rename = "isPK")]
        is_pk: bool,
        /// Whether the column is part of a key of several columns.
        #[serde(rename = "isCompositePK")]
        is_composite_pk: bool,
    },
    DropColumn {
        column: Box<Column>,
    },
    AlterColumn {
        from: Box<Column>,
        to: Box<Column>,
        /// Whether the type of `from` is an enum.
        #[serde(rename = "wasEnum")]
        was_enum: bool,
        /// Whether the type of `to` is an enum.
        #[serde(rename = "isEnum")]
        is_enum: bool,
        diff: HashMap<String, serde_json::Value>,
    },
    RenameColumn {
        from: Box<Column>,
        to: Box<Column>,
    },
    /// `ALTER TABLE ... RENAME CONSTRAINT` (keys and foreign keys whose
    /// derived name follows a table or column rename).
    RenameConstraint {
        schema: String,
        table: String,
        from: String,
        to: String,
    },
    /// `ALTER INDEX ... RENAME TO`.
    RenameIndex {
        schema: String,
        from: String,
        to: String,
    },
    CreateIndex {
        index: Index,
    },
    DropIndex {
        index: Index,
    },
    CreateFk {
        fk: ForeignKey,
    },
    DropFk {
        fk: ForeignKey,
    },
    AddPk {
        pk: PrimaryKey,
    },
    DropPk {
        pk: PrimaryKey,
    },
    AddUnique {
        unique: UniqueConstraint,
    },
    DropUnique {
        unique: UniqueConstraint,
    },
    AddCheck {
        check: CheckConstraint,
    },
    DropCheck {
        check: CheckConstraint,
    },
    CreateSchema {
        name: String,
    },
    DropSchema {
        name: String,
    },
    RenameSchema {
        from: Schema,
        to: Schema,
    },
    CreateEnum {
        #[serde(rename = "enum")]
        enum_: Enum,
    },
    DropEnum {
        #[serde(rename = "enum")]
        enum_: Enum,
    },
    AlterEnum {
        from: Enum,
        to: Enum,
        diff: Vec<EnumDiff>,
    },
    CreateSequence {
        sequence: Sequence,
    },
    DropSequence {
        sequence: Sequence,
    },
    CreateView {
        view: View,
    },
    DropView {
        view: View,
    },
    CreateRole {
        role: Role,
    },
    DropRole {
        role: Role,
    },
    CreatePolicy {
        policy: Policy,
    },
    DropPolicy {
        policy: Policy,
    },
    AlterTable {
        old_table: Table,
        new_table: Table,
    },
    RecreateFk {
        old_fk: ForeignKey,
        new_fk: ForeignKey,
    },
    RecreateUnique {
        old_unique: UniqueConstraint,
        new_unique: UniqueConstraint,
    },
    RecreateIndex {
        old_index: Box<Index>,
        new_index: Box<Index>,
    },
    RecreatePk {
        old_pk: PrimaryKey,
        new_pk: PrimaryKey,
    },
    RecreateCheck {
        old_check: CheckConstraint,
        new_check: CheckConstraint,
    },
    RecreatePolicy {
        old_policy: Box<Policy>,
        new_policy: Box<Policy>,
    },
    /// `ALTER SEQUENCE` with the changed options.
    AlterSequence {
        old_sequence: Sequence,
        new_sequence: Sequence,
    },
    /// `ALTER ROLE` with the changed flags.
    AlterRole {
        old_role: Role,
        new_role: Role,
    },
    /// Recreates an enum type whose values were removed or reordered.
    ///
    /// The columns of the type become text while the type is dropped and
    /// created, then go back to it. This fails when a row holds a removed value.
    RecreateEnum {
        old_enum: Enum,
        new_enum: Enum,
        /// Columns typed with the enum before the migration; converted to
        /// text while the type is recreated.
        columns: Vec<Column>,
        /// Columns typed with the enum after the migration; converted back
        /// and given their default.
        restore: Vec<Column>,
    },
}

/// One enum label change.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct EnumDiff {
    /// Change kind, e.g. `"added"`.
    pub r#type: String,
    /// The label.
    pub value: String,
    /// The existing label to insert before (`ADD VALUE ... BEFORE`); `None`
    /// appends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_value: Option<String>,
}

/// A table with everything that `CREATE TABLE` declares in it.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RichTable {
    pub name: String,
    pub schema: String,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    pub pk: Option<PrimaryKey>,
    pub uniques: Vec<UniqueConstraint>,
    pub checks: Vec<CheckConstraint>,
    pub policies: Vec<Policy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_rls_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_unlogged: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_temporary: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherits: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tablespace: Option<String>,
}

#[derive(Default)]
struct CreatedTableEntities<'a> {
    columns: Vec<&'a Column>,
    indexes: Vec<&'a Index>,
    foreign_keys: Vec<&'a ForeignKey>,
    primary_keys: Vec<&'a PrimaryKey>,
    unique_constraints: Vec<&'a UniqueConstraint>,
    check_constraints: Vec<&'a CheckConstraint>,
    policies: Vec<&'a Policy>,
}

struct DiffIndex<'a> {
    table_diffs: HashMap<&'a str, &'a EntityDiff>,
    types: HashMap<(EntityKind, &'a str), DiffType>,
    created_by_table: HashMap<String, CreatedTableEntities<'a>>,
}

impl<'a> DiffIndex<'a> {
    fn new(diffs: &'a [EntityDiff]) -> Self {
        let mut table_diffs = HashMap::new();
        let mut created_by_table = HashMap::<String, CreatedTableEntities<'a>>::new();

        for diff in diffs {
            if diff.kind == EntityKind::Table {
                table_diffs.insert(diff.name.as_str(), diff);
            }
            if diff.diff_type != DiffType::Create {
                continue;
            }

            let Some(entity) = diff.right.as_ref() else {
                continue;
            };
            let Some(table_key) = Generator::get_parent_table_key(diff) else {
                continue;
            };
            let entries = created_by_table.entry(table_key).or_default();
            match entity {
                PostgresEntity::Column(value) => entries.columns.push(value),
                PostgresEntity::Index(value) => entries.indexes.push(value),
                PostgresEntity::ForeignKey(value) => entries.foreign_keys.push(value),
                PostgresEntity::PrimaryKey(value) => entries.primary_keys.push(value),
                PostgresEntity::UniqueConstraint(value) => {
                    entries.unique_constraints.push(value);
                }
                PostgresEntity::CheckConstraint(value) => entries.check_constraints.push(value),
                PostgresEntity::Policy(value) => entries.policies.push(value),
                _ => {}
            }
        }

        Self {
            table_diffs,
            types: diffs
                .iter()
                .map(|d| ((d.kind, d.name.as_str()), d.diff_type))
                .collect(),
            created_by_table,
        }
    }

    fn table_diff(&self, table_key: &str) -> Option<&'a EntityDiff> {
        self.table_diffs.get(table_key).copied()
    }
}

fn rich_table_to_table(table: &RichTable) -> Table {
    Table {
        schema: table.schema.clone().into(),
        name: table.name.clone().into(),
        is_unlogged: table.is_unlogged,
        is_temporary: table.is_temporary,
        inherits: table.inherits.clone().map(Into::into),
        tablespace: table.tablespace.clone().map(Into::into),
        is_rls_enabled: table.is_rls_enabled,
        comment: table.comment.clone().map(Into::into),
    }
}

/// A column that is dropped and added again: one that becomes generated or
/// gets another expression, and a generated one that reads a retyped column.
#[derive(Clone, Copy)]
struct Regenerated<'a> {
    old: &'a Column,
    /// `None` where the migration drops the column.
    new: Option<&'a Column>,
}

/// The keys, foreign keys, indexes and checks that go before anything else
/// changes, as they could keep it from changing. Those that the schema still
/// has come back last.
#[derive(Default)]
struct Replaced {
    /// The statements, and whether they have a footprint: that of an altered
    /// entity is with its creation.
    drops: Vec<(EntityKind, JsonStatement, bool)>,
    /// The entities that do not change themselves.
    creates: Vec<(EntityKind, JsonStatement)>,
}

/// The SQL of a migration and the footprint of each of its statements.
#[derive(Default)]
pub(crate) struct Emitted {
    pub(crate) sqls: Vec<String>,
    pub(crate) footprints: Vec<Footprint>,
    /// What the statements lose that no snapshot has.
    pub(crate) warnings: Vec<String>,
}

impl Emitted {
    /// Adds `sqls`, the SQL of `statements`.
    fn push(&mut self, sqls: Vec<String>, statements: &[KitStatement<'_>]) {
        self.footprints.extend(
            statements
                .iter()
                .map(|statement| statement.footprint(&sqls)),
        );
        self.sqls.extend(sqls);
    }

    fn push_one(&mut self, sql: String, statement: &KitStatement<'_>) {
        self.push(vec![sql], std::slice::from_ref(statement));
    }
}

struct GenContext<'a> {
    diff: &'a [EntityDiff],
    index: DiffIndex<'a>,
    changes: Changes<'a>,
    regenerated: Vec<Regenerated<'a>>,
    /// The [`column_key`]s of `regenerated`.
    regenerated_keys: HashSet<String>,
    prev: Option<&'a PostgresDDL>,
    cur: Option<&'a PostgresDDL>,
    created_tables: Vec<String>,
    dropped_tables: Vec<String>,
    replaced: Replaced,
    /// Columns (`schema.table.name`) an enum recreation converts back to
    /// the enum and gives their default; their own alter skips the default.
    enum_restored_columns: HashSet<String>,
    /// Tables that gain or change columns, keys or indexes after the table
    /// creates, if there are any: an FK of a created table to one has to wait.
    incomplete_tables: HashSet<String>,
}

fn column_key(column: &Column) -> String {
    format!("{}.{}.{}", column.schema, column.table, column.name)
}

impl<'a> GenContext<'a> {
    fn new(
        diff: &'a [EntityDiff],
        prev: Option<&'a PostgresDDL>,
        cur: Option<&'a PostgresDDL>,
        renames: &'a RenameHints,
    ) -> Self {
        let created_tables = diff
            .iter()
            .filter(|d| d.diff_type == DiffType::Create && d.kind == EntityKind::Table)
            .map(|d| d.name.clone())
            .collect();
        let dropped_tables = diff
            .iter()
            .filter(|d| d.diff_type == DiffType::Drop && d.kind == EntityKind::Table)
            .map(|d| d.name.clone())
            .collect();
        let mut ctx = Self {
            diff,
            index: DiffIndex::new(diff),
            changes: prev.zip(cur).map_or_else(Changes::default, |(prev, cur)| {
                Changes::between(prev, cur, renames, cur)
            }),
            regenerated: Vec::new(),
            regenerated_keys: HashSet::new(),
            prev,
            cur,
            created_tables,
            dropped_tables,
            replaced: Replaced::default(),
            enum_restored_columns: HashSet::new(),
            incomplete_tables: HashSet::new(),
        };
        ctx.regenerated = ctx.collect_regenerated();
        let keys = ctx.regenerated.iter().map(|column| column_key(column.old));
        ctx.regenerated_keys = keys.collect();
        ctx.replaced = ctx.collect_replaced();
        ctx.incomplete_tables = ctx.collect_incomplete_tables();
        ctx.enum_restored_columns = ctx.collect_enum_restored_columns();
        ctx
    }

    /// What the diff does with the entity `key` of `kind`.
    fn diff_for(&self, kind: EntityKind, key: &str) -> Option<DiffType> {
        self.index.types.get(&(kind, key)).copied()
    }

    fn is_table(&self, key: &str, diff_type: DiffType) -> bool {
        self.index
            .table_diff(key)
            .is_some_and(|d| d.diff_type == diff_type)
    }

    fn on_dropped_table(&self, d: &EntityDiff) -> bool {
        Generator::get_parent_table_key(d).is_some_and(|key| self.is_table(&key, DiffType::Drop))
    }

    fn on_created_table(&self, d: &EntityDiff) -> bool {
        Generator::get_parent_table_key(d).is_some_and(|key| self.is_table(&key, DiffType::Create))
    }

    /// drizzle-kit keeps an FK drop unless its table is dropped while the
    /// referenced table survives (`DROP TABLE` removes it then). FKs
    /// between two dropped tables are dropped first, which makes the order
    /// of the table drops irrelevant.
    fn keep_fk_drop(&self, fk: &ForeignKey) -> bool {
        let is_dropped = |schema: &str, table: &str| {
            self.is_table(&Generator::table_key(schema, table), DiffType::Drop)
        };
        let from_dropped = is_dropped(&fk.schema, &fk.table);
        let to_dropped = (fk.schema != fk.schema_to || fk.table != fk.table_to)
            && is_dropped(&fk.schema_to, &fk.table_to);
        !(from_dropped && !to_dropped)
    }

    fn sorted_drops(&self) -> Vec<String> {
        topological_sort_tables_for_drop(&self.dropped_tables, self.diff)
    }

    fn is_enum_recreate(&self, d: &EntityDiff) -> bool {
        matches!(
            (&d.left, &d.right),
            (Some(PostgresEntity::Enum(old)), Some(PostgresEntity::Enum(new)))
                if old.values != new.values
                    && !Generator::enum_values_are_pure_additions(&old.values, &new.values)
        )
    }

    /// Whether `d` is of a column in [`regenerated`](Self::regenerated).
    fn is_regenerated(&self, d: &EntityDiff) -> bool {
        matches!(&d.left, Some(PostgresEntity::Column(old))
            if self.regenerated_keys.contains(&column_key(old)))
    }

    /// The generated columns that become ordinary ones, before and after. They
    /// keep their values.
    fn ungenerated(&self) -> impl Iterator<Item = (&'a EntityDiff, &'a Column, &'a Column)> {
        self.diff.iter().filter_map(|d| match (&d.left, &d.right) {
            (Some(PostgresEntity::Column(old)), Some(PostgresEntity::Column(new)))
                if old.generated.is_some() && new.generated.is_none() =>
            {
                Some((d, old, new))
            }
            _ => None,
        })
    }

    /// Fills [`regenerated`](Self::regenerated).
    fn collect_regenerated(&self) -> Vec<Regenerated<'a>> {
        let mut seen = HashSet::new();
        let mut columns: Vec<_> = self
            .diff
            .iter()
            .filter_map(|d| match (&d.left, &d.right) {
                (Some(PostgresEntity::Column(old)), Some(PostgresEntity::Column(new)))
                    if Generator::column_needs_recreate(old, new) =>
                {
                    seen.insert(column_key(old));
                    let new = Some(new);
                    Some(Regenerated { old, new })
                }
                _ => None,
            })
            .collect();
        let (Some(prev), Some(cur)) = (self.prev, self.cur) else {
            return columns;
        };
        for old in prev.columns.list() {
            let Some(generated) = &old.generated else {
                continue;
            };
            let table = (&*old.schema, &*old.table);
            let key = Generator::table_key(table.0, table.1);
            if self.is_table(&key, DiffType::Drop)
                || !self.changes.are_read_in(table, &generated.expression)
            {
                continue;
            }
            let new = cur.columns.one(&old.schema, &old.table, &old.name);
            if new.is_none_or(|new| new.generated.is_some()) && seen.insert(column_key(old)) {
                columns.push(Regenerated { old, new });
            }
        }
        // A generated column goes before the ones that it reads.
        columns.sort_by_key(|column| column.old.generated.is_none());
        columns
    }

    fn is_enum_type(ddl: &PostgresDDL, column: &Column) -> bool {
        let schema = column.type_schema.as_deref().unwrap_or("public");
        ddl.enums.one(schema, &column.sql_type).is_some()
    }

    /// Columns the recreation of an enum converts back to it: those still
    /// typed with it after the migration.
    fn collect_enum_restored_columns(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for d in self.diff.iter().filter(|d| self.is_enum_recreate(d)) {
            let (Some(PostgresEntity::Enum(old)), Some(PostgresEntity::Enum(new))) =
                (&d.left, &d.right)
            else {
                continue;
            };
            let (_, restore) = self.enum_recreate_columns(old, new);
            out.extend(restore.iter().map(column_key));
        }
        out
    }

    /// The statement for one diff entry, with the cross-entity context the
    /// plain conversion lacks.
    fn statement_for(&self, d: &EntityDiff) -> Option<JsonStatement> {
        let stmt = Generator::diff_to_statement_with_context(d, &self.index, self.cur)?;
        Some(match stmt {
            JsonStatement::RecreateEnum {
                old_enum, new_enum, ..
            } => {
                let (columns, restore) = self.enum_recreate_columns(&old_enum, &new_enum);
                JsonStatement::RecreateEnum {
                    old_enum,
                    new_enum,
                    columns,
                    restore,
                }
            }
            JsonStatement::AlterColumn { from, to, .. } => {
                let from = Box::new(Generator::ungenerate(*from, &to));
                let mut diff = Generator::build_column_diff(&from, &to);
                // A push leaves an enum that the schema does not declare out of
                // `prev`. The schema of the type still tells it from a built-in.
                let is_named = from
                    .type_schema
                    .as_deref()
                    .is_some_and(|schema| schema != "pg_catalog");
                let was_enum = is_named
                    || self
                        .prev
                        .is_some_and(|prev| Self::is_enum_type(prev, &from));
                let is_enum = self
                    .cur
                    .map_or(to.type_schema.is_some(), |cur| Self::is_enum_type(cur, &to));
                if self.enum_restored_columns.contains(&column_key(&to)) {
                    // The enum recreation already restored this default.
                    diff.remove("default");
                }
                if diff.is_empty() {
                    return None;
                }
                JsonStatement::AlterColumn {
                    from,
                    to,
                    was_enum,
                    is_enum,
                    diff,
                }
            }
            other => other,
        })
    }

    /// The columns of a check's table that its expression names, in `ddl`.
    fn check_columns_in(ddl: Option<&PostgresDDL>, check: &CheckConstraint) -> Vec<String> {
        ddl.map(|ddl| {
            check_columns(
                &check.value,
                ddl.columns
                    .for_table(&check.schema, &check.table)
                    .into_iter()
                    .map(|column| column.name.as_ref()),
            )
        })
        .unwrap_or_default()
    }

    /// drizzle-kit's statements for `stmt`, for their footprints.
    #[allow(clippy::too_many_lines)]
    fn kit_statements<'s>(&'s self, stmt: &'s JsonStatement) -> Vec<KitStatement<'s>> {
        let kit = match stmt {
            JsonStatement::CreateTable { .. } | JsonStatement::AlterTable { .. } => {
                return Vec::new();
            }
            JsonStatement::DropTable { table, .. } => KitStatement::DropTable {
                schema: &table.schema,
                name: &table.name,
            },
            JsonStatement::RenameTable { schema, from, to } => {
                KitStatement::RenameTable { schema, from, to }
            }
            JsonStatement::AddColumn { column, .. } => KitStatement::AddColumn(column),
            JsonStatement::DropColumn { column } => KitStatement::DropColumn(column),
            JsonStatement::AlterColumn { from, to, .. } => KitStatement::AlterColumn { from, to },
            JsonStatement::RenameColumn { from, to } => KitStatement::RenameColumn {
                schema: &from.schema,
                table: &from.table,
                from: &from.name,
                to: &to.name,
            },
            JsonStatement::RenameConstraint {
                schema,
                table,
                from,
                to,
            } => {
                let Some(cur) = self.cur else {
                    return Vec::new();
                };
                let (kind, columns) = if let Some(pk) = cur.pks.one(schema, to) {
                    let columns = pk.columns.iter().map(ToString::to_string).collect();
                    (ConstraintKind::PrimaryKey, columns)
                } else if let Some(unique) = cur.uniques.one(schema, to) {
                    let columns = unique.columns.iter().map(ToString::to_string).collect();
                    (ConstraintKind::Unique, columns)
                } else if let Some(fk) = cur
                    .fks
                    .for_table(schema, table)
                    .into_iter()
                    .find(|fk| fk.name == *to)
                {
                    let columns = fk.columns.iter().map(ToString::to_string).collect();
                    (ConstraintKind::ForeignKey, columns)
                } else if let Some(check) = cur
                    .checks
                    .for_table(schema, table)
                    .into_iter()
                    .find(|check| check.name == *to)
                {
                    (
                        ConstraintKind::Check,
                        Self::check_columns_in(self.cur, check),
                    )
                } else {
                    return Vec::new();
                };
                KitStatement::RenameConstraint {
                    schema,
                    table,
                    from,
                    to,
                    kind,
                    columns,
                }
            }
            JsonStatement::RenameIndex { schema, from, to } => {
                let Some(index) = self.cur.and_then(|cur| cur.indexes.one(schema, to)) else {
                    return Vec::new();
                };
                KitStatement::RenameIndex {
                    schema,
                    table: &index.table,
                    from,
                    to,
                    columns: index
                        .columns
                        .iter()
                        .filter(|column| !column.is_expression)
                        .map(|column| column.value.as_ref())
                        .collect(),
                }
            }
            JsonStatement::CreateIndex { index } => KitStatement::CreateIndex(index),
            JsonStatement::DropIndex { index } => KitStatement::DropIndex(index),
            JsonStatement::RecreateIndex {
                old_index,
                new_index,
            } => KitStatement::RecreateIndex {
                from: old_index,
                to: new_index,
            },
            JsonStatement::CreateFk { fk } => KitStatement::CreateFk(fk),
            JsonStatement::DropFk { fk } => KitStatement::DropFk(fk),
            JsonStatement::RecreateFk { new_fk, .. } => KitStatement::RecreateFk(new_fk),
            JsonStatement::AddPk { pk } => KitStatement::AddPk(pk),
            JsonStatement::DropPk { pk } => KitStatement::DropPk(pk),
            JsonStatement::RecreatePk { old_pk, new_pk } => KitStatement::AlterPk {
                from: old_pk,
                to: new_pk,
                // A dropped column took the old key with it.
                deleted: old_pk.columns.iter().any(|column| {
                    self.cur.is_some_and(|cur| {
                        cur.columns
                            .one(&old_pk.schema, &old_pk.table, column)
                            .is_none()
                    })
                }),
            },
            JsonStatement::AddUnique { unique } => KitStatement::AddUnique(unique),
            JsonStatement::DropUnique { unique } => KitStatement::DropUnique(unique),
            JsonStatement::RecreateUnique {
                old_unique,
                new_unique,
            } => KitStatement::AlterUnique {
                from: old_unique,
                to: new_unique,
            },
            JsonStatement::AddCheck { check } => KitStatement::AddCheck {
                check,
                columns: Self::check_columns_in(self.cur, check),
            },
            JsonStatement::DropCheck { check } => KitStatement::DropCheck {
                check,
                columns: Self::check_columns_in(self.prev, check),
            },
            JsonStatement::RecreateCheck {
                old_check,
                new_check,
            } => KitStatement::AlterCheck {
                to: new_check,
                new_columns: Self::check_columns_in(self.cur, new_check),
                old_columns: Self::check_columns_in(self.prev, old_check),
            },
            JsonStatement::CreateSchema { name } => KitStatement::CreateSchema(name),
            JsonStatement::DropSchema { name } => KitStatement::DropSchema(name),
            JsonStatement::RenameSchema { from, to } => KitStatement::RenameSchema {
                from: &from.name,
                to: &to.name,
            },
            JsonStatement::CreateEnum { enum_ } => KitStatement::CreateEnum(enum_),
            JsonStatement::DropEnum { enum_ } => KitStatement::DropEnum(enum_),
            JsonStatement::AlterEnum { to, .. } => KitStatement::AlterEnum(to),
            JsonStatement::RecreateEnum {
                new_enum, columns, ..
            } => KitStatement::RecreateEnum {
                to: new_enum,
                columns: columns.iter().collect(),
            },
            JsonStatement::CreateSequence { sequence } => KitStatement::CreateSequence(sequence),
            JsonStatement::DropSequence { sequence } => KitStatement::DropSequence(sequence),
            JsonStatement::AlterSequence { new_sequence, .. } => {
                KitStatement::AlterSequence(new_sequence)
            }
            JsonStatement::CreateView { view } => KitStatement::CreateView(view),
            JsonStatement::DropView { view } => KitStatement::DropView(view),
            JsonStatement::CreateRole { role } => KitStatement::CreateRole(&role.name),
            JsonStatement::DropRole { role } => KitStatement::DropRole(&role.name),
            JsonStatement::AlterRole { new_role, .. } => KitStatement::AlterRole(&new_role.name),
            JsonStatement::CreatePolicy { policy } => KitStatement::CreatePolicy(policy),
            JsonStatement::DropPolicy { policy } => KitStatement::DropPolicy(policy),
            JsonStatement::RecreatePolicy {
                old_policy,
                new_policy,
            } => {
                // drizzle-kit alters a policy in place unless its `AS` or
                // `FOR` changes.
                if old_policy.as_clause == new_policy.as_clause
                    && old_policy.for_clause == new_policy.for_clause
                {
                    KitStatement::AlterPolicy(new_policy)
                } else {
                    KitStatement::RecreatePolicy(new_policy)
                }
            }
        };
        vec![kit]
    }

    /// The columns an enum recreation converts to text (every column typed
    /// with the enum before the migration, including ones dropped later in
    /// it) and the ones it converts back (still typed with the enum after).
    /// Dropped tables and regenerated columns are not there at that time.
    fn enum_recreate_columns(
        &self,
        old_enum: &Enum,
        new_enum: &Enum,
    ) -> (Vec<Column>, Vec<Column>) {
        let typed_in = |ddl: &PostgresDDL, enum_: &Enum| -> Vec<Column> {
            ddl.columns
                .list()
                .iter()
                .filter(|column| Generator::column_is_enum(column, enum_))
                .filter(|column| !self.regenerated_keys.contains(&column_key(column)))
                .filter(|column| {
                    let table = Generator::table_key(&column.schema, &column.table);
                    !self.is_table(&table, DiffType::Drop)
                })
                .cloned()
                .collect()
        };
        let Some(cur) = self.cur else {
            return (Vec::new(), Vec::new());
        };
        let Some(prev) = self.prev else {
            let columns = typed_in(cur, new_enum);
            return (columns.clone(), columns);
        };
        // Every column using the type now, including ones a later step
        // drops: DROP TYPE needs them gone.
        let columns = typed_in(prev, old_enum);
        let converted: HashSet<String> = columns.iter().map(column_key).collect();
        let restore = typed_in(cur, new_enum)
            .into_iter()
            .filter(|column| converted.contains(&column_key(column)))
            .collect();
        (columns, restore)
    }

    /// The defaults that name a recreated enum, on columns of another type:
    /// each column, and the default that it has again afterwards.
    fn enum_defaults(&self) -> Vec<(&'a Column, Option<&'a str>)> {
        let Some(prev) = self.prev else {
            return Vec::new();
        };
        let columns = prev.columns.list().iter().filter(|column| {
            let default = column.default.as_deref();
            let table = Generator::table_key(&column.schema, &column.table);
            default.is_some_and(|sql| self.changes.has_enum_in(sql))
                && !self.is_table(&table, DiffType::Drop)
                && !self.diff.iter().any(|d| {
                    matches!((&d.left, &d.right),
                        (Some(PostgresEntity::Enum(old)), Some(_)) if self.is_enum_recreate(d)
                            && Generator::column_is_enum(column, old))
                })
        });
        columns
            .map(|old| {
                let cur = self.cur.map(|cur| &cur.columns);
                let new = cur.and_then(|c| c.one(&old.schema, &old.table, &old.name));
                // The alter of the column sets another one.
                let new = new
                    .filter(|new| !Generator::build_column_diff(old, new).contains_key("default"));
                let default = new.and_then(|new| new.default.as_deref());
                (old, default)
            })
            .collect()
    }

    /// Fills [`incomplete_tables`](Self::incomplete_tables).
    fn collect_incomplete_tables(&self) -> HashSet<String> {
        let created: HashSet<&String> = self.created_tables.iter().collect();
        if created.is_empty() {
            return HashSet::new();
        }
        self.diff
            .iter()
            .filter(|d| d.diff_type != DiffType::Drop)
            .filter_map(|d| {
                let is_part = matches!(
                    d.right.as_ref()?,
                    PostgresEntity::Column(_)
                        | PostgresEntity::PrimaryKey(_)
                        | PostgresEntity::UniqueConstraint(_)
                        | PostgresEntity::Index(_)
                );
                is_part
                    .then(|| Generator::get_parent_table_key(d))
                    .flatten()
            })
            .filter(|key| !created.contains(key))
            // What these tables get back.
            .chain(self.replaced.creates.iter().filter_map(|(_, statement)| {
                let (schema, table) = match statement {
                    JsonStatement::AddPk { pk } => (&pk.schema, &pk.table),
                    JsonStatement::AddUnique { unique } => (&unique.schema, &unique.table),
                    JsonStatement::CreateIndex { index } => (&index.schema, &index.table),
                    _ => return None,
                };
                Some(Generator::table_key(schema, table))
            }))
            .collect()
    }

    /// Created tables in dependency order, each with its inlined columns and
    /// constraints. Returns what is left out for later: FKs inside a reference
    /// cycle, FKs to a table whose columns or keys only change or appear later
    /// in this migration, and policies, which can read any table and view.
    fn push_created_tables(&self, out: &mut Emitted) -> Deferred {
        let sorted = topological_sort_tables_for_create(&self.created_tables, self.diff);
        let mut deferred = Deferred::default();
        let mut rich_tables = Vec::new();
        for table_key in &sorted.ordered {
            let Some(table_diff) = self.index.table_diff(table_key) else {
                continue;
            };
            let Some(PostgresEntity::Table(table)) = &table_diff.right else {
                continue;
            };
            let mut rich_table = Generator::build_rich_table(table, &self.index);
            // Policies only take effect with row-level security on; drizzle-kit
            // enables it for every table that has one.
            if !rich_table.policies.is_empty() {
                rich_table.is_rls_enabled = Some(true);
            }
            let (inline_fks, later_fks): (Vec<_>, Vec<_>) =
                rich_table.foreign_keys.into_iter().partition(|fk| {
                    !Generator::is_cycle_fk(fk, &sorted.cycle_tables)
                        && !self
                            .incomplete_tables
                            .contains(&Generator::table_key(&fk.schema_to, &fk.table_to))
                });
            rich_table.foreign_keys = inline_fks;
            deferred.fks.extend(later_fks);
            deferred.policies.append(&mut rich_table.policies);
            out.push_one(
                Generator::create_table_sql(&rich_table),
                &KitStatement::CreateTable {
                    schema: &rich_table.schema,
                    name: &rich_table.name,
                    pk: rich_table.pk.as_ref().map(|pk| pk.name.as_ref()),
                    uniques: rich_table.uniques.iter().map(|u| u.name.as_ref()).collect(),
                    columns: rich_table.columns.iter().collect(),
                },
            );
            // drizzle-kit adds every new foreign key with a statement of its
            // own; these are part of `CREATE TABLE`.
            for fk in &rich_table.foreign_keys {
                out.push(Vec::new(), &[KitStatement::CreateFk(fk)]);
            }
            if sorted.cycle_tables.is_empty() {
                Generator::push_created_table_extras(out, &rich_table);
            } else {
                rich_tables.push(rich_table);
            }
        }
        for rich_table in &rich_tables {
            Generator::push_created_table_extras(out, rich_table);
        }
        deferred
    }

    /// Row-level security toggles for tables that exist before and after.
    ///
    /// A table has RLS when it enables it explicitly or has any policy
    /// (drizzle-kit enables RLS for tables with policies), so adding the
    /// first policy enables it and removing the last one disables it unless
    /// the table enables it explicitly.
    fn rls_toggles(&self) -> Vec<(String, String, bool)> {
        let mut out = Vec::new();
        if let (Some(prev), Some(cur)) = (self.prev, self.cur) {
            for table in cur.tables.list() {
                let Some(prev_table) = prev.tables.one(&table.schema, &table.name) else {
                    continue;
                };
                let was = prev_table.is_rls_enabled.unwrap_or(false)
                    || !prev
                        .policies
                        .for_table(&table.schema, &table.name)
                        .is_empty();
                let is = table.is_rls_enabled.unwrap_or(false)
                    || !cur
                        .policies
                        .for_table(&table.schema, &table.name)
                        .is_empty();
                if was != is {
                    out.push((table.schema.to_string(), table.name.to_string(), is));
                }
            }
        } else {
            for d in self
                .diff
                .iter()
                .filter(|d| d.kind == EntityKind::Table && d.diff_type == DiffType::Alter)
            {
                if let (Some(PostgresEntity::Table(old)), Some(PostgresEntity::Table(new))) =
                    (&d.left, &d.right)
                {
                    let was = old.is_rls_enabled.unwrap_or(false);
                    let is = new.is_rls_enabled.unwrap_or(false);
                    if was != is {
                        out.push((new.schema.to_string(), new.name.to_string(), is));
                    }
                }
            }
        }
        out
    }

    /// Fills [`replaced`](Self::replaced).
    fn collect_replaced(&self) -> Replaced {
        let mut replaced = Replaced::default();
        // The columns of the keys and unique indexes that go, by table: a
        // foreign key to them has to go first.
        let mut keys: Vec<(&str, &str, Vec<&str>)> = Vec::new();
        for d in self.diff.iter().filter(|d| d.diff_type != DiffType::Create) {
            let Some(old) = d.left.as_ref().filter(|old| table_part(old).is_some()) else {
                continue;
            };
            let goes_with_table = match old {
                PostgresEntity::ForeignKey(fk) => !self.keep_fk_drop(fk),
                _ => self.on_dropped_table(d),
            };
            if goes_with_table && d.diff_type == DiffType::Drop {
                continue;
            }
            keys.extend(unique_columns(old));
            if let Some(drop) = Generator::drop_diff_to_statement(old) {
                let has_footprint = d.diff_type == DiffType::Drop;
                replaced.drops.push((d.kind, drop, has_footprint));
            }
        }

        // What does not change itself is the same in `prev` and `cur`.
        let Some(cur) = self.cur else {
            return replaced;
        };
        let has_replaced = |schema: &str, table: &str, columns: &[Cow<'static, str>]| {
            columns
                .iter()
                .any(|c| self.is_column_dropped(schema, table, c))
        };
        let mut kept = Vec::new();
        for pk in cur.pks.list() {
            if has_replaced(&pk.schema, &pk.table, &pk.columns) {
                kept.push(PostgresEntity::PrimaryKey(pk.clone()));
            }
        }
        for unique in cur.uniques.list() {
            if has_replaced(&unique.schema, &unique.table, &unique.columns) {
                kept.push(PostgresEntity::UniqueConstraint(unique.clone()));
            }
        }
        for index in cur.indexes.list() {
            let mut keys = index.columns.iter().filter(|key| !key.is_expression);
            // One of a view that becomes a table is not in the diff.
            let table = Generator::table_key(&index.schema, &index.table);
            if self.changes.invalidate_index(index)
                || self.is_table(&table, DiffType::Create)
                || keys.any(|key| self.is_column_dropped(&index.schema, &index.table, &key.value))
            {
                kept.push(PostgresEntity::Index(index.clone()));
            }
        }
        for check in cur.checks.list() {
            if self
                .changes
                .invalidate((&check.schema, &check.table), &check.value)
            {
                kept.push(PostgresEntity::CheckConstraint(check.clone()));
            }
        }
        kept.retain(|entity| self.is_unchanged(entity));
        keys.extend(kept.iter().filter_map(unique_columns));

        let has_retyped = |schema: &str, table: &str, columns: &[Cow<'static, str>]| {
            has_replaced(schema, table, columns)
                || columns.iter().any(|c| {
                    self.changes.replace_column((schema, table), c)
                        && !self.stays_integer(schema, table, c)
                })
        };
        let mut kept_fks = Vec::new();
        for fk in cur.fks.list() {
            let is_key = |(schema, table, columns): &(&str, &str, Vec<&str>)| {
                fk.schema_to == *schema
                    && fk.table_to == *table
                    && fk.columns_to.len() == columns.len()
                    && fk
                        .columns_to
                        .iter()
                        .all(|column| columns.contains(&&**column))
            };
            if has_retyped(&fk.schema, &fk.table, &fk.columns)
                || has_retyped(&fk.schema_to, &fk.table_to, &fk.columns_to)
                || keys.iter().any(is_key)
            {
                let fk = PostgresEntity::ForeignKey(fk.clone());
                if self.is_unchanged(&fk) {
                    kept_fks.push(fk);
                }
            }
        }

        for entity in kept.iter().chain(&kept_fks) {
            if let (Some(kind), Some(drop), Some(create)) = (
                table_part(entity),
                Generator::drop_diff_to_statement(entity),
                Generator::create_diff_to_statement(entity, &self.index),
            ) {
                replaced.drops.push((kind, drop, true));
                replaced.creates.push((kind, create));
            }
        }
        replaced
    }

    /// Whether `entity` is not in the diff and there before the migration.
    fn is_unchanged(&self, entity: &PostgresEntity) -> bool {
        let (kind, schema, table, name) = match entity {
            PostgresEntity::PrimaryKey(e) => (EntityKind::PrimaryKey, &e.schema, &e.table, &e.name),
            PostgresEntity::UniqueConstraint(e) => {
                (EntityKind::UniqueConstraint, &e.schema, &e.table, &e.name)
            }
            PostgresEntity::ForeignKey(e) => (EntityKind::ForeignKey, &e.schema, &e.table, &e.name),
            PostgresEntity::CheckConstraint(e) => {
                (EntityKind::CheckConstraint, &e.schema, &e.table, &e.name)
            }
            PostgresEntity::Index(e) => (EntityKind::Index, &e.schema, &e.table, &e.name),
            _ => return false,
        };
        self.diff_for(kind, &format!("{schema}.{table}.{name}"))
            .is_none()
    }

    /// Whether a surviving column is dropped and added again.
    fn is_column_dropped(&self, schema: &str, table: &str, name: &str) -> bool {
        let key = format!("{schema}.{table}.{name}");
        self.regenerated_keys.contains(&key)
            || self
                .ungenerated()
                .any(|(d, old, _)| d.name == key && Generator::is_virtual(old))
    }

    /// Whether a column has an integer type before and after. PostgreSQL then
    /// keeps a foreign key of it, with what a snapshot does not tell of one, such
    /// as `MATCH FULL`.
    fn stays_integer(&self, schema: &str, table: &str, name: &str) -> bool {
        let is_integer = |ddl: Option<&PostgresDDL>| {
            let column = ddl.and_then(|ddl| ddl.columns.one(schema, table, name));
            column.is_some_and(|column| {
                column.dimensions.unwrap_or(0) == 0
                    && matches!(
                        PgTypeCategory::from_sql_type(&column.sql_type),
                        PgTypeCategory::SmallInt
                            | PgTypeCategory::Integer
                            | PgTypeCategory::BigInt
                            | PgTypeCategory::SmallSerial
                            | PgTypeCategory::Serial
                            | PgTypeCategory::BigSerial
                    )
            })
        };
        is_integer(self.prev) && is_integer(self.cur)
    }

    /// Drops the changed, replaced and unwanted entities of `kind`. An index of
    /// one of the dropped `views` is gone with it.
    fn push_drops(&self, out: &mut Emitted, kind: EntityKind, views: &[&View]) {
        for (of, drop, has_footprint) in &self.replaced.drops {
            if *of == kind && !is_on_view(drop, views) {
                let sqls = Generator::statement_to_sqls(drop.clone());
                let kit = has_footprint.then(|| self.kit_statements(drop));
                out.push(sqls, &kit.unwrap_or_default());
            }
        }
    }

    /// Creates the new, changed and replaced entities of `kind`. An index of a
    /// view waits for that.
    fn push_creates(&self, out: &mut Emitted, kind: EntityKind, views: &[&View]) {
        let changed = self
            .diff
            .iter()
            .filter(|d| d.kind == kind && d.diff_type != DiffType::Drop)
            .filter(|d| !self.on_created_table(d))
            .filter_map(|d| self.statement_for(d));
        let kept = self.replaced.creates.iter();
        let kept = kept
            .filter(|(of, _)| *of == kind)
            .map(|(_, create)| create.clone());
        for statement in changed.chain(kept) {
            if !is_on_view(&statement, views) {
                let sqls = Generator::statement_to_sqls(statement.clone());
                out.push(sqls, &self.kit_statements(&statement));
            }
        }
    }

    /// The views to drop and create, and the policies to recreate: the changed
    /// ones, and those that keep a changed column or view from changing.
    fn dependents(&self) -> Dependents<'a> {
        let mut dropped = Vec::new();
        let mut created = Vec::new();
        for d in self.diff {
            match (&d.left, &d.right) {
                (Some(PostgresEntity::View(old)), Some(PostgresEntity::View(new)))
                    if Generator::view_needs_recreate(old, new) =>
                {
                    dropped.push(old);
                    created.push(new);
                }
                (Some(PostgresEntity::View(old)), None) if !old.is_existing => dropped.push(old),
                (None, Some(PostgresEntity::View(new))) if !new.is_existing => created.push(new),
                _ => {}
            }
        }

        let mut changes = self.changes.clone();
        for view in dropped.iter().copied() {
            changes.add_view(view);
        }
        let mut readers = Vec::new();
        if let (Some(prev), Some(cur)) = (self.prev, self.cur)
            && !changes.is_empty()
        {
            let is_dropped: HashSet<_> = dropped.iter().map(|v| (&v.schema, &v.name)).collect();
            // A view that the schema does not manage any more could not be
            // created again: PostgreSQL then says that it is in the way.
            let managed: HashMap<_, _> = cur
                .views
                .list()
                .iter()
                .filter(|view| !view.is_existing)
                .map(|view| ((&view.schema, &view.name), view))
                .collect();
            let others = prev.views.list().iter().filter(|view| {
                let name = (&view.schema, &view.name);
                !view.is_existing && !is_dropped.contains(&name) && managed.contains_key(&name)
            });
            for view in changes.add_readers(others) {
                dropped.push(view);
                created.push(managed[&(&view.schema, &view.name)]);
            }

            let policies = prev.policies.list().iter();
            readers = policies
                .filter(|old| changes.are_read_by(old))
                .filter_map(|old| {
                    let new = cur.policies.one(&old.schema, &old.table, &old.name)?;
                    let key = format!("{}.{}.{}", old.schema, old.table, old.name);
                    let is_unchanged = self.diff_for(EntityKind::Policy, &key).is_none();
                    is_unchanged.then_some((old, new))
                })
                .collect();
        }

        let mut dropped_policies = Vec::new();
        let mut altered_policies = Vec::new();
        for d in self.diff {
            match (&d.left, &d.right) {
                (Some(PostgresEntity::Policy(old)), Some(PostgresEntity::Policy(new))) => {
                    altered_policies.push((old, new));
                }
                // One on a dropped table goes with it, unless it is in the way
                // of something before that.
                (Some(PostgresEntity::Policy(old)), None)
                    if !self.on_dropped_table(d) || changes.are_read_by(old) =>
                {
                    dropped_policies.push(old);
                }
                _ => {}
            }
        }

        Dependents {
            dropped_views: changes.order_dropped_views(&dropped),
            created_views: order_views(&created, |view| &view.name),
            dropped_policies,
            altered_policies,
            recreated_policies: readers,
        }
    }
}

/// Whether `statement` is for an index of one of the `views`.
fn is_on_view(statement: &JsonStatement, views: &[&View]) -> bool {
    let index = match statement {
        JsonStatement::CreateIndex { index } | JsonStatement::DropIndex { index } => index,
        JsonStatement::RecreateIndex { new_index, .. } => new_index,
        _ => return false,
    };
    let mut views = views.iter();
    views.any(|view| view.schema == index.schema && view.name == index.table)
}

/// The kind of a key, foreign key, index or check.
fn table_part(entity: &PostgresEntity) -> Option<EntityKind> {
    Some(match entity {
        PostgresEntity::PrimaryKey(_) => EntityKind::PrimaryKey,
        PostgresEntity::UniqueConstraint(_) => EntityKind::UniqueConstraint,
        PostgresEntity::Index(_) => EntityKind::Index,
        PostgresEntity::ForeignKey(_) => EntityKind::ForeignKey,
        PostgresEntity::CheckConstraint(_) => EntityKind::CheckConstraint,
        _ => return None,
    })
}

/// The schema, table and columns of a key or index that a foreign key can
/// refer to.
fn unique_columns(entity: &PostgresEntity) -> Option<(&str, &str, Vec<&str>)> {
    fn names<'c>(columns: &'c [Cow<'static, str>]) -> Vec<&'c str> {
        columns.iter().map(|column| &**column).collect()
    }
    Some(match entity {
        PostgresEntity::PrimaryKey(pk) => (&pk.schema, &pk.table, names(&pk.columns)),
        PostgresEntity::UniqueConstraint(u) => (&u.schema, &u.table, names(&u.columns)),
        PostgresEntity::Index(index) if index.is_unique && index.where_clause.is_none() => {
            let columns = index
                .columns
                .iter()
                .map(|c| (!c.is_expression).then_some(&*c.value));
            (&index.schema, &index.table, columns.collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

/// What a created table gets after its `CREATE TABLE`.
#[derive(Default)]
struct Deferred {
    fks: Vec<ForeignKey>,
    policies: Vec<Policy>,
}

/// The views and policies that a migration drops, creates, or both.
struct Dependents<'a> {
    /// A view precedes the ones it reads.
    dropped_views: Vec<&'a View>,
    /// A view follows the ones it reads.
    created_views: Vec<&'a View>,
    dropped_policies: Vec<&'a Policy>,
    /// Policies that change, before and after.
    altered_policies: Vec<(&'a Policy, &'a Policy)>,
    /// Policies that read something that changes, before and after.
    recreated_policies: Vec<(&'a Policy, &'a Policy)>,
}

impl Dependents<'_> {
    /// A schema has no grants or comments of a view, so they do not come back
    /// with it. An index of a materialized view does if `cur` lists it.
    fn warnings(&self, cur: Option<&PostgresDDL>) -> Vec<String> {
        let created: HashSet<_> = self
            .created_views
            .iter()
            .map(|view| (&view.schema, &view.name))
            .collect();
        self.dropped_views
            .iter()
            .filter(|view| created.contains(&(&view.schema, &view.name)))
            .map(|view| {
                let kind = if view.materialized {
                    "Materialized view"
                } else {
                    "View"
                };
                let has_indexes =
                    cur.is_some_and(|cur| !cur.indexes.for_table(&view.schema, &view.name).is_empty());
                let lost = if view.materialized && !has_indexes {
                    "indexes, grants and comments"
                } else {
                    "grants and comments"
                };
                format!(
                    "{kind} {} is dropped and created again, without the {lost} that it has in the database.",
                    Generator::qualified_name(&view.schema, &view.name)
                )
            })
            .collect()
    }
}

/// Renders PostgreSQL entity diffs as SQL statements in dependency order.
pub struct Generator {
    /// Has no effect: this generator never joins statements.
    pub breakpoints: bool,
}

impl Default for Generator {
    fn default() -> Self {
        Self::new()
    }
}

impl Generator {
    /// Creates a generator.
    #[must_use]
    pub const fn new() -> Self {
        Self { breakpoints: true }
    }

    /// Sets [`breakpoints`](Self::breakpoints).
    #[must_use]
    pub const fn with_breakpoints(mut self, breakpoints: bool) -> Self {
        self.breakpoints = breakpoints;
        self
    }

    /// The SQL and footprints of statements that run before the diff's own,
    /// such as renames.
    pub(crate) fn statements_with_footprints(
        statements: Vec<JsonStatement>,
        prev_ddl: Option<&PostgresDDL>,
        cur_ddl: Option<&PostgresDDL>,
    ) -> (Vec<String>, Vec<Footprint>) {
        let renames = RenameHints::default();
        let ctx = GenContext::new(&[], prev_ddl, cur_ddl, &renames);
        let mut out = Emitted::default();
        for statement in statements {
            let sqls = Self::statement_to_sqls(statement.clone());
            out.push(sqls, &ctx.kit_statements(&statement));
        }
        (out.sqls, out.footprints)
    }

    /// Generates SQL statements from entity diffs; same as
    /// [`generate_with_ddl`](Self::generate_with_ddl) without the current DDL.
    #[must_use]
    pub fn generate(&self, diff: &[EntityDiff]) -> Vec<String> {
        self.generate_with_context(diff, None, None)
    }

    /// Generate SQL statements from a set of entity diffs, with access to the
    /// full *current* DDL for cross-entity lookups (e.g. finding the columns
    /// that depend on an enum being recreated).
    ///
    /// Statement ordering:
    ///
    /// 1. creates of schemas, and `ADD VALUE` of enums,
    /// 2. drops of everything that is replaced, or keeps something from
    ///    changing: policies, views, foreign keys, tables, checks, indexes,
    ///    keys, and generated columns or their expression; what the schema
    ///    still has comes back in steps 8 to 10,
    /// 3. creates of enums, sequences and roles,
    /// 4. recreation of enums whose values were removed or reordered,
    /// 5. table creates (with inlined columns and constraints; foreign keys
    ///    whose target is only completed later in the migration wait for step
    ///    9, policies for step 10),
    /// 6. table alters (row-level security, logging, tablespace, comment),
    /// 7. column adds, drops and alters,
    /// 8. generated-column adds,
    /// 9. primary-key, unique, index, foreign-key and check creates on
    ///    surviving tables,
    /// 10. view creates, policy creates,
    /// 11. enum, sequence, role and schema drops.
    #[must_use]
    pub fn generate_with_ddl(
        &self,
        diff: &[EntityDiff],
        cur_ddl: Option<&PostgresDDL>,
    ) -> Vec<String> {
        self.generate_with_context(diff, None, cur_ddl)
    }

    /// [`generate_with_ddl`](Self::generate_with_ddl) with the *previous*
    /// DDL as well, which lets the generator see what a dependent object
    /// looked like before the migration (enum-typed columns, row-level
    /// security implied by policies, serial columns).
    #[must_use]
    pub fn generate_with_context(
        &self,
        diff: &[EntityDiff],
        prev_ddl: Option<&PostgresDDL>,
        cur_ddl: Option<&PostgresDDL>,
    ) -> Vec<String> {
        self.generate_with_footprints(diff, prev_ddl, cur_ddl, &RenameHints::default())
            .sqls
    }

    /// [`generate_with_context`](Self::generate_with_context) with the
    /// footprint of each statement, for a format 10 snapshot. `prev_ddl` has
    /// the names after `renames`, but its SQL expressions those before.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn generate_with_footprints(
        &self,
        diff: &[EntityDiff],
        prev_ddl: Option<&PostgresDDL>,
        cur_ddl: Option<&PostgresDDL>,
        renames: &RenameHints,
    ) -> Emitted {
        let ctx = GenContext::new(diff, prev_ddl, cur_ddl, renames);
        let dependents = ctx.dependents();
        let mut sqls = Emitted {
            warnings: dependents.warnings(cur_ddl),
            ..Emitted::default()
        };

        let push_diff = |out: &mut Emitted, d: &EntityDiff| {
            if let Some(stmt) = ctx.statement_for(d) {
                let sqls = Self::statement_to_sqls(stmt.clone());
                out.push(sqls, &ctx.kit_statements(&stmt));
            }
        };
        let of = |kind: EntityKind, diff_type: DiffType| {
            diff.iter()
                .filter(move |d| d.kind == kind && d.diff_type == diff_type)
        };

        // 1. New schemas and enum values. A recreated enum comes in step 4.
        for d in of(EntityKind::Schema, DiffType::Create) {
            push_diff(&mut sqls, d);
        }
        for d in of(EntityKind::Enum, DiffType::Alter) {
            if !ctx.is_enum_recreate(d) {
                push_diff(&mut sqls, d);
            }
        }

        // 2. Drops, each before what it depends on.
        for policy in &dependents.dropped_policies {
            sqls.push_one(
                Self::drop_policy_sql(policy),
                &KitStatement::DropPolicy(policy),
            );
        }
        for (old, _) in &dependents.altered_policies {
            // The create in step 10 has the footprint.
            sqls.push(vec![Self::drop_policy_sql(old)], &[]);
        }
        for (old, _) in &dependents.recreated_policies {
            sqls.push_one(Self::drop_policy_sql(old), &KitStatement::DropPolicy(old));
        }
        for view in &dependents.dropped_views {
            sqls.push_one(Self::drop_view_sql(view), &KitStatement::DropView(view));
        }
        // Without those between two dropped tables, the order of the tables does
        // not matter.
        let dropped_views = &dependents.dropped_views;
        ctx.push_drops(&mut sqls, EntityKind::ForeignKey, dropped_views);
        for table_key in &ctx.sorted_drops() {
            if let Some(table_diff) = ctx.index.table_diff(table_key)
                && table_diff.diff_type == DiffType::Drop
            {
                push_diff(&mut sqls, table_diff);
            }
        }
        for kind in [
            EntityKind::CheckConstraint,
            EntityKind::Index,
            EntityKind::UniqueConstraint,
            EntityKind::PrimaryKey,
        ] {
            ctx.push_drops(&mut sqls, kind, dropped_views);
        }
        for (d, old, new) in ctx.ungenerated() {
            // What else changes comes in step 7.
            let is_last = ctx.statement_for(d).is_none();
            let kit = KitStatement::AlterColumn { from: old, to: new };
            let kit: &[_] = if is_last { &[kit] } else { &[] };
            sqls.push(Self::ungenerate_column_sqls(old), kit);
        }
        for Regenerated { old, new } in &ctx.regenerated {
            let sql = Self::drop_column_sql(old);
            if new.is_some() {
                // The add in step 8 has the footprint.
                sqls.push(vec![sql], &[]);
            } else {
                sqls.push_one(sql, &KitStatement::DropColumn(old));
            }
        }

        // 3. Enums, sequences and roles. One can have the name of something
        //    that step 2 dropped.
        for d in of(EntityKind::Enum, DiffType::Create) {
            push_diff(&mut sqls, d);
        }
        for kind in [EntityKind::Sequence, EntityKind::Role] {
            for d in of(kind, DiffType::Create) {
                push_diff(&mut sqls, d);
            }
            for d in of(kind, DiffType::Alter) {
                push_diff(&mut sqls, d);
            }
        }

        // 4. Enums whose values were removed or reordered are recreated
        //    before any new table or column can use them (DROP TYPE fails
        //    while a column of the old type exists).
        let enum_defaults = ctx.enum_defaults();
        for (column, _) in &enum_defaults {
            sqls.push(vec![Self::set_default_sql(column, None)], &[]);
        }
        for d in of(EntityKind::Enum, DiffType::Alter) {
            if ctx.is_enum_recreate(d) {
                push_diff(&mut sqls, d);
            }
        }
        for (column, default) in &enum_defaults {
            if default.is_some() {
                sqls.push(vec![Self::set_default_sql(column, *default)], &[]);
            }
        }

        // 5. Table creates in dependency order.
        let deferred = ctx.push_created_tables(&mut sqls);

        // 6. Table alters: row-level security toggles, then the rest.
        for (schema, name, enable) in ctx.rls_toggles() {
            if !enable {
                sqls.warnings.push(format!(
                    "Row-level security of {} is turned off: everyone with access to the table sees every row.",
                    Self::qualified_name(&schema, &name)
                ));
            }
            sqls.push_one(
                Self::alter_rls_sql(&schema, &name, enable),
                &KitStatement::AlterRls {
                    schema: &schema,
                    name: &name,
                    enabled: enable,
                },
            );
        }
        for d in of(EntityKind::Table, DiffType::Alter) {
            push_diff(&mut sqls, d);
        }

        // 7. Columns.
        let is_generated = |d: &EntityDiff| matches!(&d.right, Some(PostgresEntity::Column(new)) if new.generated.is_some());
        for d in of(EntityKind::Column, DiffType::Create) {
            if !ctx.on_created_table(d) && !is_generated(d) {
                push_diff(&mut sqls, d);
            }
        }
        for d in of(EntityKind::Column, DiffType::Drop) {
            if !ctx.on_dropped_table(d) && !ctx.is_regenerated(d) {
                push_diff(&mut sqls, d);
            }
        }
        for d in of(EntityKind::Column, DiffType::Alter) {
            if !ctx.is_regenerated(d) {
                push_diff(&mut sqls, d);
            }
        }

        // 8. Generated columns, now that those they read have their type.
        for d in of(EntityKind::Column, DiffType::Create) {
            if !ctx.on_created_table(d) && is_generated(d) {
                push_diff(&mut sqls, d);
            }
        }
        for new in ctx.regenerated.iter().filter_map(|column| column.new) {
            let sqls_of = Self::split_joined_commands(Self::add_column_sql(new, false));
            sqls.push(sqls_of, &[KitStatement::RecreateColumn(new)]);
        }

        // 9. Keys, indexes and checks on surviving tables. A foreign key can
        //    refer to a new key or unique index.
        let created_views = &dependents.created_views;
        for kind in [
            EntityKind::PrimaryKey,
            EntityKind::UniqueConstraint,
            EntityKind::Index,
        ] {
            ctx.push_creates(&mut sqls, kind, created_views);
        }
        for fk in &deferred.fks {
            sqls.push_one(Self::add_fk_sql(fk), &KitStatement::CreateFk(fk));
        }
        for kind in [EntityKind::ForeignKey, EntityKind::CheckConstraint] {
            ctx.push_creates(&mut sqls, kind, created_views);
        }

        // 10. View creates (after every table/column they may select from),
        //    then policies.
        for view in &dependents.created_views {
            sqls.push_one(Self::create_view_sql(view), &KitStatement::CreateView(view));
            let indexes = cur_ddl.map_or(&[][..], |cur| cur.indexes.list()).iter();
            for index in indexes.filter(|i| i.schema == view.schema && i.table == view.name) {
                sqls.push_one(
                    Self::create_index_sql(index),
                    &KitStatement::CreateIndex(index),
                );
            }
        }
        for d in of(EntityKind::Policy, DiffType::Create) {
            if !ctx.on_created_table(d) {
                push_diff(&mut sqls, d);
            }
        }
        for policy in &deferred.policies {
            sqls.push_one(
                Self::create_policy_sql(policy),
                &KitStatement::CreatePolicy(policy),
            );
        }
        for (old, new) in &dependents.altered_policies {
            let statement = JsonStatement::RecreatePolicy {
                old_policy: Box::new((*old).clone()),
                new_policy: Box::new((*new).clone()),
            };
            sqls.push(
                vec![Self::create_policy_sql(new)],
                &ctx.kit_statements(&statement),
            );
        }
        for (_, new) in &dependents.recreated_policies {
            sqls.push_one(
                Self::create_policy_sql(new),
                &KitStatement::CreatePolicy(new),
            );
        }

        // 11. Drops of top-level entities, after the column alters that
        //     move columns off a dropped enum or sequence, the policies that
        //     referenced a dropped role, and everything inside a dropped
        //     schema.
        for kind in [
            EntityKind::Enum,
            EntityKind::Sequence,
            EntityKind::Role,
            EntityKind::Schema,
        ] {
            for d in of(kind, DiffType::Drop) {
                push_diff(&mut sqls, d);
            }
        }

        sqls
    }

    /// A view whose definition (or another property `PostgreSQL` cannot
    /// alter in place) changed is dropped and created again.
    pub(crate) fn view_needs_recreate(old: &View, new: &View) -> bool {
        !(old.is_existing || new.is_existing)
    }

    fn alter_rls_sql(schema: &str, name: &str, enable: bool) -> String {
        format!(
            "ALTER TABLE {} {} ROW LEVEL SECURITY;",
            Self::qualified_name(schema, name),
            if enable { "ENABLE" } else { "DISABLE" }
        )
    }

    fn get_parent_table_key(d: &EntityDiff) -> Option<String> {
        let (schema, table) = match d.right.as_ref().or(d.left.as_ref())? {
            PostgresEntity::Column(e) => (&e.schema, &e.table),
            PostgresEntity::Policy(e) => (&e.schema, &e.table),
            PostgresEntity::Index(e) => (&e.schema, &e.table),
            PostgresEntity::ForeignKey(e) => (&e.schema, &e.table),
            PostgresEntity::PrimaryKey(e) => (&e.schema, &e.table),
            PostgresEntity::UniqueConstraint(e) => (&e.schema, &e.table),
            PostgresEntity::CheckConstraint(e) => (&e.schema, &e.table),
            _ => return None,
        };
        Some(Self::table_key(schema, table))
    }

    fn table_key(schema: &str, table: &str) -> String {
        format!("{schema}.{table}")
    }

    fn is_cycle_fk(fk: &ForeignKey, cycle_tables: &HashSet<String>) -> bool {
        cycle_tables.contains(&Self::table_key(&fk.schema, &fk.table))
            && cycle_tables.contains(&Self::table_key(&fk.schema_to, &fk.table_to))
    }

    fn push_created_table_extras(out: &mut Emitted, table: &RichTable) {
        out.push(Self::created_table_comments_sql(table), &[]);

        for index in &table.indexes {
            out.push_one(
                Self::create_index_sql(index),
                &KitStatement::CreateIndex(index),
            );
        }

        // drizzle-kit's `CREATE TABLE` enables it, with no statement of its
        // own.
        if table.is_rls_enabled.unwrap_or(false) {
            out.push(
                vec![format!(
                    "ALTER TABLE {} ENABLE ROW LEVEL SECURITY;",
                    Self::qualified_name(&table.schema, &table.name)
                )],
                &[],
            );
        }
    }

    fn build_rich_table(table: &Table, diff_index: &DiffIndex<'_>) -> RichTable {
        let table_key = format!("{}.{}", table.schema, table.name);
        let entities = diff_index.created_by_table.get(&table_key);
        let columns = entities
            .map(|entries| {
                entries
                    .columns
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let indexes = entities
            .map(|entries| {
                entries
                    .indexes
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let foreign_keys = entities
            .map(|entries| {
                entries
                    .foreign_keys
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let uniques = entities
            .map(|entries| {
                entries
                    .unique_constraints
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let checks = entities
            .map(|entries| {
                entries
                    .check_constraints
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let policies = entities
            .map(|entries| {
                entries
                    .policies
                    .iter()
                    .map(|value| (*value).clone())
                    .collect()
            })
            .unwrap_or_default();
        let pk = entities
            .and_then(|entries| entries.primary_keys.first())
            .map(|value| (*value).clone());

        RichTable {
            name: table.name.to_string(),
            schema: table.schema.to_string(),
            is_rls_enabled: table.is_rls_enabled,
            is_unlogged: table.is_unlogged,
            is_temporary: table.is_temporary,
            inherits: table.inherits.as_ref().map(ToString::to_string),
            tablespace: table.tablespace.as_ref().map(ToString::to_string),
            columns,
            indexes,
            foreign_keys,
            pk,
            uniques,
            checks,
            policies,
            comment: table.comment.as_ref().map(ToString::to_string),
        }
    }

    /// The statement for one diff entry. `None` for what another statement
    /// covers, and for privileges.
    fn diff_to_statement_with_context(
        d: &EntityDiff,
        diff_index: &DiffIndex<'_>,
        cur_ddl: Option<&PostgresDDL>,
    ) -> Option<JsonStatement> {
        match d.diff_type {
            DiffType::Create => Self::create_diff_to_statement(d.right.as_ref()?, diff_index),
            DiffType::Drop => Self::drop_diff_to_statement(d.left.as_ref()?),
            DiffType::Alter => {
                Self::alter_diff_to_statement(d.left.as_ref(), d.right.as_ref(), cur_ddl)
            }
        }
    }

    fn create_diff_to_statement(
        right: &PostgresEntity,
        diff_index: &DiffIndex<'_>,
    ) -> Option<JsonStatement> {
        match right {
            // `public` always exists. drizzle-rs snapshots list it and
            // drizzle-kit snapshots leave it implicit, so it is never created.
            PostgresEntity::Schema(s) if s.name == "public" => None,
            PostgresEntity::Schema(s) => Some(JsonStatement::CreateSchema {
                name: s.name.to_string(),
            }),
            PostgresEntity::Enum(e) => Some(JsonStatement::CreateEnum { enum_: e.clone() }),
            PostgresEntity::Sequence(s) => Some(JsonStatement::CreateSequence {
                sequence: s.clone(),
            }),
            PostgresEntity::Role(r) => Some(JsonStatement::CreateRole { role: r.clone() }),
            // An existing view is managed outside the schema: never created.
            PostgresEntity::View(v) if v.is_existing => None,
            PostgresEntity::View(v) => Some(JsonStatement::CreateView { view: v.clone() }),
            PostgresEntity::Column(c) => {
                let (is_pk, is_composite_pk) = Self::check_column_pk_status(c, diff_index);
                Some(JsonStatement::AddColumn {
                    column: Box::new(c.clone()),
                    is_pk,
                    is_composite_pk,
                })
            }
            PostgresEntity::Index(i) => Some(JsonStatement::CreateIndex { index: i.clone() }),
            PostgresEntity::ForeignKey(f) => Some(JsonStatement::CreateFk { fk: f.clone() }),
            PostgresEntity::PrimaryKey(p) => Some(JsonStatement::AddPk { pk: p.clone() }),
            PostgresEntity::UniqueConstraint(u) => {
                Some(JsonStatement::AddUnique { unique: u.clone() })
            }
            PostgresEntity::CheckConstraint(c) => {
                Some(JsonStatement::AddCheck { check: c.clone() })
            }
            PostgresEntity::Policy(p) => Some(JsonStatement::CreatePolicy { policy: p.clone() }),
            PostgresEntity::Table(_) | PostgresEntity::Privilege(_) => None,
        }
    }

    fn drop_diff_to_statement(left: &PostgresEntity) -> Option<JsonStatement> {
        match left {
            // Never dropped; see `create_diff_to_statement`.
            PostgresEntity::Schema(s) if s.name == "public" => None,
            PostgresEntity::Schema(s) => Some(JsonStatement::DropSchema {
                name: s.name.to_string(),
            }),
            PostgresEntity::Enum(e) => Some(JsonStatement::DropEnum { enum_: e.clone() }),
            PostgresEntity::Sequence(s) => Some(JsonStatement::DropSequence {
                sequence: s.clone(),
            }),
            PostgresEntity::Role(r) => Some(JsonStatement::DropRole { role: r.clone() }),
            // An existing view is managed outside the schema: never dropped.
            PostgresEntity::View(v) if v.is_existing => None,
            PostgresEntity::View(v) => Some(JsonStatement::DropView { view: v.clone() }),
            PostgresEntity::Table(t) => Some(JsonStatement::DropTable {
                table: t.clone(),
                table_key: format!("{}.{}", t.schema, t.name),
            }),
            PostgresEntity::Column(c) => Some(JsonStatement::DropColumn {
                column: Box::new(c.clone()),
            }),
            PostgresEntity::Index(i) => Some(JsonStatement::DropIndex { index: i.clone() }),
            PostgresEntity::ForeignKey(f) => Some(JsonStatement::DropFk { fk: f.clone() }),
            PostgresEntity::PrimaryKey(p) => Some(JsonStatement::DropPk { pk: p.clone() }),
            PostgresEntity::UniqueConstraint(u) => {
                Some(JsonStatement::DropUnique { unique: u.clone() })
            }
            PostgresEntity::CheckConstraint(c) => {
                Some(JsonStatement::DropCheck { check: c.clone() })
            }
            PostgresEntity::Policy(p) => Some(JsonStatement::DropPolicy { policy: p.clone() }),
            PostgresEntity::Privilege(_) => None,
        }
    }

    /// Whether `old` is a subsequence of `new`: every old value
    /// still exists and their relative order is preserved, so the change is
    /// expressible with `ALTER TYPE ... ADD VALUE`.
    pub(crate) fn enum_values_are_pure_additions(
        old: &[std::borrow::Cow<'static, str>],
        new: &[std::borrow::Cow<'static, str>],
    ) -> bool {
        let mut new_iter = new.iter();
        old.iter()
            .all(|old_value| new_iter.any(|new_value| new_value == old_value))
    }

    fn alter_diff_to_statement(
        left: Option<&PostgresEntity>,
        right: Option<&PostgresEntity>,
        cur_ddl: Option<&PostgresDDL>,
    ) -> Option<JsonStatement> {
        match (left, right) {
            (Some(PostgresEntity::Enum(old)), Some(PostgresEntity::Enum(new))) => {
                if old.values == new.values {
                    return None;
                }
                if !Self::enum_values_are_pure_additions(&old.values, &new.values) {
                    // Removed or reordered values: PostgreSQL cannot express
                    // this with ALTER TYPE, so recreate the type
                    // (drizzle-kit parity).
                    let columns: Vec<_> = cur_ddl
                        .map_or(&[][..], |ddl| ddl.columns.list())
                        .iter()
                        .filter(|column| Self::column_is_enum(column, new))
                        .cloned()
                        .collect();
                    return Some(JsonStatement::RecreateEnum {
                        old_enum: old.clone(),
                        new_enum: new.clone(),
                        restore: columns.clone(),
                        columns,
                    });
                }
                let mut diffs = Vec::new();
                for (idx, val) in new.values.iter().enumerate() {
                    if !old.values.iter().any(|v| v == val) {
                        let before_value = new
                            .values
                            .iter()
                            .skip(idx + 1)
                            .find(|candidate| {
                                old.values.iter().any(|old_value| old_value == *candidate)
                            })
                            .map(ToString::to_string);
                        diffs.push(EnumDiff {
                            r#type: "added".to_string(),
                            value: val.to_string(),
                            before_value,
                        });
                    }
                }
                if diffs.is_empty() {
                    None
                } else {
                    Some(JsonStatement::AlterEnum {
                        from: old.clone(),
                        to: new.clone(),
                        diff: diffs,
                    })
                }
            }
            (Some(PostgresEntity::Column(old)), Some(PostgresEntity::Column(new))) => {
                if Self::column_needs_recreate(old, new) {
                    None
                } else {
                    let diff = Self::build_column_diff(old, new);
                    if diff.is_empty() {
                        return None;
                    }
                    let is_custom = |column: &Column| {
                        column
                            .type_schema
                            .as_deref()
                            .is_some_and(|schema| !schema.eq_ignore_ascii_case("pg_catalog"))
                    };
                    Some(JsonStatement::AlterColumn {
                        from: Box::new(old.clone()),
                        to: Box::new(new.clone()),
                        was_enum: is_custom(old),
                        is_enum: is_custom(new),
                        diff,
                    })
                }
            }
            (Some(PostgresEntity::Table(old)), Some(PostgresEntity::Table(new))) => {
                if Self::alter_table_sql(old, new).is_some() {
                    Some(JsonStatement::AlterTable {
                        old_table: old.clone(),
                        new_table: new.clone(),
                    })
                } else {
                    None
                }
            }
            (Some(PostgresEntity::ForeignKey(old)), Some(PostgresEntity::ForeignKey(new))) => {
                Some(JsonStatement::RecreateFk {
                    old_fk: old.clone(),
                    new_fk: new.clone(),
                })
            }
            (
                Some(PostgresEntity::UniqueConstraint(old)),
                Some(PostgresEntity::UniqueConstraint(new)),
            ) => Some(JsonStatement::RecreateUnique {
                old_unique: old.clone(),
                new_unique: new.clone(),
            }),
            (Some(PostgresEntity::Index(old)), Some(PostgresEntity::Index(new))) => {
                Some(JsonStatement::RecreateIndex {
                    old_index: Box::new(old.clone()),
                    new_index: Box::new(new.clone()),
                })
            }
            (Some(PostgresEntity::PrimaryKey(old)), Some(PostgresEntity::PrimaryKey(new))) => {
                Some(JsonStatement::RecreatePk {
                    old_pk: old.clone(),
                    new_pk: new.clone(),
                })
            }
            (
                Some(PostgresEntity::CheckConstraint(old)),
                Some(PostgresEntity::CheckConstraint(new)),
            ) => Some(JsonStatement::RecreateCheck {
                old_check: old.clone(),
                new_check: new.clone(),
            }),
            (Some(PostgresEntity::Policy(old)), Some(PostgresEntity::Policy(new))) => {
                Some(JsonStatement::RecreatePolicy {
                    old_policy: Box::new(old.clone()),
                    new_policy: Box::new(new.clone()),
                })
            }
            (Some(PostgresEntity::Sequence(old)), Some(PostgresEntity::Sequence(new))) => {
                if Self::alter_sequence_sql(old, new).is_some() {
                    Some(JsonStatement::AlterSequence {
                        old_sequence: old.clone(),
                        new_sequence: new.clone(),
                    })
                } else {
                    None
                }
            }
            (Some(PostgresEntity::Role(old)), Some(PostgresEntity::Role(new))) => {
                if Self::alter_role_sql(old, new).is_some() {
                    Some(JsonStatement::AlterRole {
                        old_role: old.clone(),
                        new_role: new.clone(),
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Returns two flags for a column of `CREATE TABLE`: whether it gets an inline
    /// `PRIMARY KEY`, and whether it is part of a composite key.
    ///
    /// The first holds only for the single column of a default-named key on a table
    /// that this diff creates. On an existing table the key is a separate
    /// `ADD CONSTRAINT`, so writing it inline too would create it twice.
    fn check_column_pk_status(col: &Column, diff_index: &DiffIndex<'_>) -> (bool, bool) {
        let table_key = format!("{}.{}", col.schema, col.table);
        let table_created_this_diff = diff_index
            .table_diff(&table_key)
            .is_some_and(|table_diff| table_diff.diff_type == DiffType::Create);

        if let Some(entries) = diff_index.created_by_table.get(&table_key) {
            for pk in &entries.primary_keys {
                if pk.columns.contains(&col.name) {
                    let is_composite = pk.columns.len() > 1;
                    let default_pk_name = format!("{}_pkey", col.table);
                    let is_single_pk = table_created_this_diff
                        && pk.columns.len() == 1
                        && pk.name == default_pk_name;
                    return (is_single_pk, is_composite);
                }
            }
        }

        (false, false)
    }

    /// Whether `column` has the type `enum_`.
    pub(crate) fn column_is_enum(column: &Column, enum_: &Enum) -> bool {
        column.sql_type.as_ref() == enum_.name.as_ref()
            && column.type_schema.as_deref().unwrap_or("public") == enum_.schema.as_ref()
    }

    /// Whether the change of a column needs what reads it to be gone.
    pub(crate) fn column_is_replaced(old: &Column, new: &Column) -> bool {
        Self::column_is_dropped(old, new) || !same_type_and_collation(old, new)
    }

    /// Whether the change of a column drops it and adds it again.
    pub(crate) fn column_is_dropped(old: &Column, new: &Column) -> bool {
        Self::column_needs_recreate(old, new) || Self::is_virtual(old) && new.generated.is_none()
    }

    fn is_virtual(column: &Column) -> bool {
        let generated = column.generated.as_ref();
        generated.is_some_and(|generated| generated.gen_type == GeneratedType::Virtual)
    }

    fn drop_column_sql(column: &Column) -> String {
        format!(
            "ALTER TABLE {} DROP COLUMN {};",
            Self::qualified_name(&column.schema, &column.table),
            Self::quote_ident(&column.name)
        )
    }

    /// Makes a generated column an ordinary one with the values that it has.
    /// PostgreSQL has `DROP EXPRESSION` only for a stored one. A virtual one
    /// gives its values to another column, which takes its place.
    fn ungenerate_column_sqls(column: &Column) -> Vec<String> {
        const VALUES: &str = "__drizzle_values";

        let table = Self::qualified_name(&column.schema, &column.table);
        let name = Self::quote_ident(&column.name);
        if !Self::is_virtual(column) {
            return vec![format!(
                "ALTER TABLE {table} ALTER COLUMN {name} DROP EXPRESSION;"
            )];
        }
        let values = Column {
            name: VALUES.into(),
            ..Self::without_expression(column.clone())
        };
        let values_name = Self::quote_ident(VALUES);
        let type_sql = Self::column_type_sql(column);
        let collate = column
            .collate
            .as_deref()
            .map_or_else(String::new, |collate| {
                format!(" COLLATE {}", Self::quote_ident(collate))
            });
        vec![
            Self::add_column_sql(&values, false),
            format!(
                "ALTER TABLE {table} ALTER COLUMN {values_name} SET DATA TYPE {type_sql}{collate} USING {name};"
            ),
            Self::drop_column_sql(column),
            format!("ALTER TABLE {table} RENAME COLUMN {values_name} TO {name};"),
        ]
    }

    /// `column` as it is after [`ungenerate_column_sqls`](Self::ungenerate_column_sqls).
    fn without_expression(column: Column) -> Column {
        if Self::is_virtual(&column) {
            Column {
                generated: None,
                not_null: false,
                comment: None,
                ..column
            }
        } else {
            Column {
                generated: None,
                ..column
            }
        }
    }

    /// What `old` is when the change to `new` begins.
    fn ungenerate(old: Column, new: &Column) -> Column {
        if new.generated.is_none() {
            Self::without_expression(old)
        } else {
            old
        }
    }

    fn set_default_sql(column: &Column, default: Option<&str>) -> String {
        let clause = default.map_or_else(
            || "DROP DEFAULT".to_string(),
            |default| format!("SET DEFAULT {default}"),
        );
        format!(
            "ALTER TABLE {} ALTER COLUMN {} {clause};",
            Self::qualified_name(&column.schema, &column.table),
            Self::quote_ident(&column.name)
        )
    }

    /// Whether a column change needs `DROP COLUMN` + `ADD COLUMN`:
    /// `PostgreSQL` cannot add a generation expression to an existing column,
    /// and changing one needs `SET EXPRESSION` (PostgreSQL 17+), so like
    /// drizzle-kit the column is recreated whenever its generated expression
    /// is set or changed.
    pub(crate) fn column_needs_recreate(old: &Column, new: &Column) -> bool {
        let Some(new_generated) = new.generated.as_ref() else {
            return false;
        };
        old.generated.as_ref().is_none_or(|old_generated| {
            old_generated.gen_type != new_generated.gen_type
                || normalize_expression(&old_generated.expression)
                    != normalize_expression(&new_generated.expression)
        })
    }

    /// Build a granular diff structure for column alterations: one entry per
    /// changed property (`type`, `default`, `notNull`, `generated`,
    /// `identity`, `collate`, `comment`), compared after normalizing
    /// spellings that `PostgreSQL` treats as equal (`int4`/`INTEGER`,
    /// `'-1'::integer`/`-1`, unset identity options/their defaults).
    fn build_column_diff(old: &Column, new: &Column) -> HashMap<String, serde_json::Value> {
        use super::collection::{
            normalize_column_type_for_compare, normalize_default_for_compare,
            normalize_identity_options,
        };

        let mut diff = HashMap::new();
        let change = |from: serde_json::Value, to: serde_json::Value| {
            let mut map = serde_json::Map::new();
            map.insert("from".to_string(), from);
            map.insert("to".to_string(), to);
            serde_json::Value::Object(map)
        };
        let type_schema = |column: &Column| {
            column
                .type_schema
                .as_deref()
                .filter(|schema| !schema.eq_ignore_ascii_case("pg_catalog"))
                .map(ToString::to_string)
        };

        if normalize_column_type_for_compare(old) != normalize_column_type_for_compare(new)
            || type_schema(old) != type_schema(new)
        {
            let mut type_diff = serde_json::Map::new();
            type_diff.insert("from".to_string(), serde_json::json!(old.sql_type));
            type_diff.insert("to".to_string(), serde_json::json!(new.sql_type));
            type_diff.insert(
                "fromDimensions".to_string(),
                serde_json::json!(old.dimensions),
            );
            type_diff.insert(
                "toDimensions".to_string(),
                serde_json::json!(new.dimensions),
            );
            diff.insert("type".to_string(), serde_json::Value::Object(type_diff));

            if type_schema(old) != type_schema(new) {
                diff.insert(
                    "typeSchema".to_string(),
                    change(
                        serde_json::json!(old.type_schema),
                        serde_json::json!(new.type_schema),
                    ),
                );
            }
        }

        if old.default.as_deref().map(normalize_default_for_compare)
            != new.default.as_deref().map(normalize_default_for_compare)
        {
            diff.insert(
                "default".to_string(),
                change(
                    serde_json::json!(old.default),
                    serde_json::json!(new.default),
                ),
            );
        }

        if old.not_null != new.not_null {
            diff.insert(
                "notNull".to_string(),
                change(
                    serde_json::json!(old.not_null),
                    serde_json::json!(new.not_null),
                ),
            );
        }

        let generated_key = |column: &Column| {
            column
                .generated
                .as_ref()
                .map(|g| (normalize_expression(&g.expression), g.gen_type))
        };
        if generated_key(old) != generated_key(new) {
            diff.insert(
                "generated".to_string(),
                change(
                    serde_json::json!(old.generated),
                    serde_json::json!(new.generated),
                ),
            );
        }

        if normalize_identity_options(old) != normalize_identity_options(new) {
            diff.insert(
                "identity".to_string(),
                change(
                    serde_json::json!(old.identity),
                    serde_json::json!(new.identity),
                ),
            );
        }

        if old.collate != new.collate {
            diff.insert(
                "collate".to_string(),
                change(
                    serde_json::json!(old.collate),
                    serde_json::json!(new.collate),
                ),
            );
        }

        if old.comment != new.comment {
            diff.insert(
                "comment".to_string(),
                change(
                    serde_json::json!(old.comment),
                    serde_json::json!(new.comment),
                ),
            );
        }

        diff
    }

    fn schema_prefix(schema: &str) -> String {
        if schema == "public" {
            String::new()
        } else {
            format!("{}.", Self::quote_ident(schema))
        }
    }

    fn quote_ident(ident: &str) -> String {
        format!("\"{}\"", ident.replace('"', "\"\""))
    }

    fn quote_literal(value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }

    fn qualified_name(schema: &str, name: &str) -> String {
        format!("{}{}", Self::schema_prefix(schema), Self::quote_ident(name))
    }

    fn comment_value_sql(comment: Option<&str>) -> String {
        comment.map_or_else(|| "NULL".to_string(), Self::quote_literal)
    }

    fn comment_on_table_sql(schema: &str, table: &str, comment: Option<&str>) -> String {
        format!(
            "COMMENT ON TABLE {} IS {};",
            Self::qualified_name(schema, table),
            Self::comment_value_sql(comment)
        )
    }

    fn comment_on_column_sql(
        schema: &str,
        table: &str,
        column: &str,
        comment: Option<&str>,
    ) -> String {
        format!(
            "COMMENT ON COLUMN {}.{} IS {};",
            Self::qualified_name(schema, table),
            Self::quote_ident(column),
            Self::comment_value_sql(comment)
        )
    }

    fn created_table_comments_sql(table: &RichTable) -> Vec<String> {
        let ddl_table = rich_table_to_table(table);
        TableSQL::new(&ddl_table)
            .columns(&table.columns)
            .create_comments_sql()
    }

    /// Render a column's full type, schema-qualifying and quoting custom
    /// (enum) type names and appending array dimensions.
    fn column_type_sql(col: &Column) -> String {
        col.type_sql()
    }

    fn identity_sql(col: &Column, id: &super::ddl::Identity) -> Option<String> {
        use super::ddl::IdentityType;
        use super::grammar::PgTypeCategory;

        if PgTypeCategory::from_sql_type(&col.sql_type).is_serial() {
            return None;
        }

        let type_str = match id.type_ {
            IdentityType::Always => "ALWAYS",
            IdentityType::ByDefault => "BY DEFAULT",
        };

        let mut sql = format!(" GENERATED {type_str} AS IDENTITY");
        let mut options = Vec::new();
        if let Some(increment) = id.increment.as_ref() {
            options.push(format!("INCREMENT BY {increment}"));
        }
        if let Some(min) = id.min_value.as_ref() {
            options.push(format!("MINVALUE {min}"));
        }
        if let Some(max) = id.max_value.as_ref() {
            options.push(format!("MAXVALUE {max}"));
        }
        if let Some(start) = id.start_with.as_ref() {
            options.push(format!("START WITH {start}"));
        }
        if let Some(cache) = id.cache {
            options.push(format!("CACHE {cache}"));
        }
        if id.cycle.unwrap_or(false) {
            options.push("CYCLE".to_string());
        }
        if !options.is_empty() {
            let _ = write!(sql, " ({})", options.join(" "));
        }
        Some(sql)
    }

    /// Build the `SET GENERATED ... / SET <sequence option>` chain for an
    /// identity column whose configuration changed. Returns `None` when
    /// nothing tracked actually changed.
    fn identity_set_options_sql(
        new: &super::ddl::Identity,
        old: &super::ddl::Identity,
    ) -> Option<String> {
        use super::ddl::IdentityType;

        let mut pieces = Vec::new();
        if old.type_ != new.type_ {
            pieces.push(match new.type_ {
                IdentityType::Always => "SET GENERATED ALWAYS".to_string(),
                IdentityType::ByDefault => "SET GENERATED BY DEFAULT".to_string(),
            });
        }
        if old.increment != new.increment {
            let increment = new.increment.as_deref().unwrap_or("1");
            pieces.push(format!("SET INCREMENT BY {increment}"));
        }
        if old.min_value != new.min_value {
            match new.min_value.as_deref() {
                Some(min) => pieces.push(format!("SET MINVALUE {min}")),
                None => pieces.push("SET NO MINVALUE".to_string()),
            }
        }
        if old.max_value != new.max_value {
            match new.max_value.as_deref() {
                Some(max) => pieces.push(format!("SET MAXVALUE {max}")),
                None => pieces.push("SET NO MAXVALUE".to_string()),
            }
        }
        if old.start_with != new.start_with
            && let Some(start) = new.start_with.as_deref()
        {
            pieces.push(format!("SET START WITH {start}"));
        }
        if old.cache != new.cache {
            pieces.push(format!("SET CACHE {}", new.cache.unwrap_or(1)));
        }
        let new_cycle = new.cycle.unwrap_or(false);
        if old.cycle.unwrap_or(false) != new_cycle {
            pieces.push(if new_cycle {
                "SET CYCLE".to_string()
            } else {
                "SET NO CYCLE".to_string()
            });
        }

        if pieces.is_empty() {
            None
        } else {
            Some(pieces.join(" "))
        }
    }

    fn create_sequence_sql(s: &super::ddl::Sequence) -> String {
        s.create_sequence_sql()
    }

    fn create_table_sql(table: &RichTable) -> String {
        let ddl_table = rich_table_to_table(table);
        TableSQL::new(&ddl_table)
            .columns(&table.columns)
            .primary_key(table.pk.as_ref())
            .foreign_keys(&table.foreign_keys)
            .unique_constraints(&table.uniques)
            .check_constraints(&table.checks)
            .create_table_sql()
    }

    fn drop_constraint_sql(schema: &str, table: &str, name: &str) -> String {
        format!(
            "ALTER TABLE {} DROP CONSTRAINT {};",
            Self::qualified_name(schema, table),
            Self::quote_ident(name)
        )
    }

    fn create_enum_sql(e: &super::ddl::Enum) -> String {
        e.create_enum_sql()
    }

    fn alter_enum_sql(to: &super::ddl::Enum, diff: &[EnumDiff]) -> String {
        diff.iter()
            .map(|d| to.add_value_sql(&d.value, d.before_value.as_deref()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn add_pk_sql(pk: &super::ddl::PrimaryKey) -> String {
        pk.add_pk_sql()
    }

    fn add_unique_sql(unique: &super::ddl::UniqueConstraint) -> String {
        unique.add_unique_sql()
    }

    fn add_column_sql(column: &Column, is_pk: bool) -> String {
        let pk_clause = if is_pk { " PRIMARY KEY" } else { "" };
        let add_sql = format!(
            "ALTER TABLE {} ADD COLUMN {}{};",
            Self::qualified_name(&column.schema, &column.table),
            column.to_column_sql(),
            pk_clause
        );
        if column.comment.is_some() {
            format!(
                "{add_sql}\n{}",
                Self::comment_on_column_sql(
                    &column.schema,
                    &column.table,
                    &column.name,
                    column.comment.as_deref(),
                )
            )
        } else {
            add_sql
        }
    }

    fn add_check_sql(check: &super::ddl::CheckConstraint) -> String {
        check.add_check_sql()
    }

    fn drop_policy_sql(policy: &super::ddl::Policy) -> String {
        format!(
            "DROP POLICY {} ON {};",
            Self::quote_ident(&policy.name),
            Self::qualified_name(&policy.schema, &policy.table)
        )
    }

    /// ALTER SEQUENCE with only the changed options. Returns `None` when no
    /// tracked option differs.
    fn alter_sequence_sql(old: &Sequence, new: &Sequence) -> Option<String> {
        let mut options = Vec::new();

        if old.increment_by != new.increment_by {
            let increment = new.increment_by.as_deref().unwrap_or("1");
            options.push(format!("INCREMENT BY {increment}"));
        }
        if old.min_value != new.min_value {
            match new.min_value.as_deref() {
                Some(min) => options.push(format!("MINVALUE {min}")),
                None => options.push("NO MINVALUE".to_string()),
            }
        }
        if old.max_value != new.max_value {
            match new.max_value.as_deref() {
                Some(max) => options.push(format!("MAXVALUE {max}")),
                None => options.push("NO MAXVALUE".to_string()),
            }
        }
        if old.start_with != new.start_with
            && let Some(start) = new.start_with.as_deref()
        {
            options.push(format!("START WITH {start}"));
        }
        if old.cache_size != new.cache_size {
            let cache = new.cache_size.unwrap_or(1);
            options.push(format!("CACHE {cache}"));
        }
        if old.cycle.unwrap_or(false) != new.cycle.unwrap_or(false) {
            options.push(if new.cycle.unwrap_or(false) {
                "CYCLE".to_string()
            } else {
                "NO CYCLE".to_string()
            });
        }

        if options.is_empty() {
            return None;
        }
        Some(format!(
            "ALTER SEQUENCE {} {};",
            Self::qualified_name(&new.schema, &new.name),
            options.join(" ")
        ))
    }

    /// `ALTER ROLE` with only the changed options. Returns `None` when none
    /// changed.
    fn alter_role_sql(old: &Role, new: &Role) -> Option<String> {
        let options = Self::role_options(old, new);
        (!options.is_empty()).then(|| {
            format!(
                "ALTER ROLE {} WITH {};",
                Self::quote_ident(&new.name),
                options.join(" ")
            )
        })
    }

    /// The options that make `old` into `new`. An option that is not set has
    /// the value of a new role.
    fn role_options(old: &Role, new: &Role) -> Vec<String> {
        let mut options: Vec<String> = [
            (old.superuser, new.superuser, false, "SUPERUSER"),
            (old.create_db, new.create_db, false, "CREATEDB"),
            (old.create_role, new.create_role, false, "CREATEROLE"),
            (old.inherit, new.inherit, true, "INHERIT"),
            (old.can_login, new.can_login, false, "LOGIN"),
            (old.replication, new.replication, false, "REPLICATION"),
            (old.bypass_rls, new.bypass_rls, false, "BYPASSRLS"),
        ]
        .into_iter()
        .filter_map(|(old, new, default, option)| {
            let new = new.unwrap_or(default);
            let no = if new { "" } else { "NO" };
            (new != old.unwrap_or(default)).then(|| format!("{no}{option}"))
        })
        .collect();
        let limit = |role: &Role| role.conn_limit.unwrap_or(-1);
        if limit(old) != limit(new) {
            options.push(format!("CONNECTION LIMIT {}", limit(new)));
        }
        if old.password != new.password {
            options.push(match &new.password {
                Some(password) => format!("PASSWORD {}", Self::quote_literal(password)),
                None => "PASSWORD NULL".to_owned(),
            });
        }
        if old.valid_until != new.valid_until {
            let until = new.valid_until.as_deref().unwrap_or("infinity");
            options.push(format!("VALID UNTIL {}", Self::quote_literal(until)));
        }
        options
    }

    /// Recreate an enum whose values were removed or reordered, drizzle-kit
    /// style: convert the columns typed with it to text (dropping their
    /// defaults), drop and recreate the type, convert the columns that keep
    /// the type back with `USING`, and restore their defaults. Array columns
    /// keep their dimensions throughout. A column that moves to another type
    /// in the same migration stays text here and is converted by its own
    /// column alter.
    fn recreate_enum_sql(new_enum: &Enum, columns: &[Column], restore: &[Column]) -> String {
        let type_name = Self::qualified_name(&new_enum.schema, &new_enum.name);
        let dims = |column: &Column| "[]".repeat(column.dimensions.unwrap_or(0).max(0) as usize);
        let mut stmts = Vec::new();

        for column in columns {
            let table = Self::qualified_name(&column.schema, &column.table);
            let name = Self::quote_ident(&column.name);
            if column.default.is_some() {
                stmts.push(format!(
                    "ALTER TABLE {table} ALTER COLUMN {name} DROP DEFAULT;"
                ));
            }
            let text = format!("text{}", dims(column));
            stmts.push(format!(
                "ALTER TABLE {table} ALTER COLUMN {name} SET DATA TYPE {text} USING {name}::{text};"
            ));
        }
        stmts.push(format!("DROP TYPE {type_name};"));
        stmts.push(Self::create_enum_sql(new_enum));
        for column in restore {
            let table = Self::qualified_name(&column.schema, &column.table);
            let name = Self::quote_ident(&column.name);
            let enum_type = format!("{type_name}{}", dims(column));
            stmts.push(format!(
                "ALTER TABLE {table} ALTER COLUMN {name} SET DATA TYPE {enum_type} USING {name}::{enum_type};"
            ));
            if let Some(default) = column.default.as_deref() {
                stmts.push(format!(
                    "ALTER TABLE {table} ALTER COLUMN {name} SET DEFAULT {default};"
                ));
            }
        }

        stmts.join("\n")
    }

    /// Renders a statement as SQL strings of one command each.
    ///
    /// A driver prepares each string, which PostgreSQL rejects for several
    /// commands. [`statement_to_sql`](Self::statement_to_sql) joins them.
    pub(crate) fn statement_to_sqls(stmt: JsonStatement) -> Vec<String> {
        Self::split_joined_commands(Self::statement_to_sql(stmt))
            .into_iter()
            .filter(|sql| !sql.trim().is_empty())
            .collect()
    }

    /// Split renderer output holding several `;`-terminated commands
    /// separated by newlines into individual statements. A boundary is a `;`
    /// at the end of a line outside any string literal, quoted identifier or
    /// dollar-quoted body, so a comment or default containing `;` followed
    /// by a newline stays whole, as does a multi-line CREATE TABLE body.
    fn split_joined_commands(sql: String) -> Vec<String> {
        if !sql.contains('\n') {
            return vec![sql];
        }
        let bytes = sql.as_bytes();
        let mut out = Vec::new();
        let mut start = 0;
        let mut i = 0;
        let mut quote: Option<u8> = None;
        let mut dollar_tag: Option<&str> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(tag) = dollar_tag {
                if sql[i..].starts_with(tag) {
                    i += tag.len();
                    dollar_tag = None;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(q) = quote {
                // A doubled quote closes and immediately reopens: still
                // inside the literal either way.
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'\'' | b'"' => quote = Some(b),
                b'$' => {
                    let tag_end = sql[i + 1..]
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .map(|offset| i + 1 + offset);
                    if let Some(tag_end) = tag_end
                        && bytes[tag_end] == b'$'
                        && !sql[i + 1..tag_end].starts_with(|c: char| c.is_ascii_digit())
                    {
                        dollar_tag = Some(&sql[i..=tag_end]);
                        i = tag_end + 1;
                        continue;
                    }
                }
                b';' => {
                    let rest = &sql[i + 1..];
                    if let Some(newline) = rest.find('\n')
                        && rest[..newline].trim().is_empty()
                    {
                        out.push(sql[start..=i].to_string());
                        start = i + 1 + newline + 1;
                        i = start;
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if start < sql.len() && !sql[start..].trim().is_empty() {
            out.push(sql[start..].to_string());
        }
        out
    }

    pub(crate) fn statement_to_sql(stmt: JsonStatement) -> String {
        match stmt {
            JsonStatement::CreateSchema { name } => {
                format!("CREATE SCHEMA {};", Self::quote_ident(&name))
            }
            JsonStatement::DropSchema { name } => {
                format!("DROP SCHEMA {};", Self::quote_ident(&name))
            }
            JsonStatement::RenameSchema { from, to } => {
                format!(
                    "ALTER SCHEMA {} RENAME TO {};",
                    Self::quote_ident(&from.name),
                    Self::quote_ident(&to.name)
                )
            }
            JsonStatement::CreateEnum { enum_: e } => Self::create_enum_sql(&e),
            JsonStatement::DropEnum { enum_: e } => {
                format!("DROP TYPE {};", Self::qualified_name(&e.schema, &e.name))
            }
            JsonStatement::AlterEnum { from: _, to, diff } => Self::alter_enum_sql(&to, &diff),
            JsonStatement::CreateSequence { sequence: s } => Self::create_sequence_sql(&s),
            JsonStatement::DropSequence { sequence: s } => format!(
                "DROP SEQUENCE {};",
                Self::qualified_name(&s.schema, &s.name)
            ),
            JsonStatement::CreateTable { table } => Self::create_table_sql(&table),
            JsonStatement::DropTable { table, .. } => format!(
                "DROP TABLE {};",
                Self::qualified_name(&table.schema, &table.name)
            ),
            JsonStatement::RenameTable { schema, from, to } => format!(
                "ALTER TABLE {} RENAME TO {};",
                Self::qualified_name(&schema, &from),
                Self::quote_ident(&to)
            ),
            JsonStatement::AddColumn { column, is_pk, .. } => Self::add_column_sql(&column, is_pk),
            JsonStatement::DropColumn { column } => format!(
                "ALTER TABLE {} DROP COLUMN {};",
                Self::qualified_name(&column.schema, &column.table),
                Self::quote_ident(&column.name)
            ),
            JsonStatement::RenameColumn { from, to } => format!(
                "ALTER TABLE {} RENAME COLUMN {} TO {};",
                Self::qualified_name(&from.schema, &from.table),
                Self::quote_ident(&from.name),
                Self::quote_ident(&to.name)
            ),
            JsonStatement::RenameConstraint {
                schema,
                table,
                from,
                to,
            } => format!(
                "ALTER TABLE {} RENAME CONSTRAINT {} TO {};",
                Self::qualified_name(&schema, &table),
                Self::quote_ident(&from),
                Self::quote_ident(&to)
            ),
            JsonStatement::RenameIndex { schema, from, to } => format!(
                "ALTER INDEX {} RENAME TO {};",
                Self::qualified_name(&schema, &from),
                Self::quote_ident(&to)
            ),
            JsonStatement::AlterColumn {
                from,
                to,
                was_enum,
                is_enum,
                diff,
            } => Self::alter_column_sql(&from, &to, was_enum, is_enum, &diff).join("\n"),
            JsonStatement::CreateIndex { index } => Self::create_index_sql(&index),
            JsonStatement::DropIndex { index } => format!(
                "DROP INDEX {};",
                Self::qualified_name(&index.schema, &index.name)
            ),
            JsonStatement::CreateFk { fk } => Self::add_fk_sql(&fk),
            JsonStatement::DropFk { fk } => {
                Self::drop_constraint_sql(&fk.schema, &fk.table, &fk.name)
            }
            JsonStatement::CreateView { view } => Self::create_view_sql(&view),
            JsonStatement::DropView { view } => Self::drop_view_sql(&view),
            JsonStatement::AddPk { pk } => Self::add_pk_sql(&pk),
            JsonStatement::DropPk { pk } => {
                Self::drop_constraint_sql(&pk.schema, &pk.table, &pk.name)
            }
            JsonStatement::AddUnique { unique } => Self::add_unique_sql(&unique),
            JsonStatement::DropUnique { unique } => {
                Self::drop_constraint_sql(&unique.schema, &unique.table, &unique.name)
            }
            JsonStatement::AddCheck { check } => Self::add_check_sql(&check),
            JsonStatement::DropCheck { check } => {
                Self::drop_constraint_sql(&check.schema, &check.table, &check.name)
            }
            JsonStatement::CreateRole { role } => Self::create_role_sql(&role),
            JsonStatement::DropRole { role } => {
                format!("DROP ROLE {};", Self::quote_ident(&role.name))
            }
            JsonStatement::CreatePolicy { policy } => Self::create_policy_sql(&policy),
            JsonStatement::DropPolicy { policy } => Self::drop_policy_sql(&policy),
            JsonStatement::AlterTable {
                old_table,
                new_table,
            } => Self::alter_table_sql(&old_table, &new_table)
                .expect("alter table statement was prechecked"),
            JsonStatement::RecreateFk { new_fk, .. } => Self::add_fk_sql(&new_fk),
            JsonStatement::RecreateUnique { new_unique, .. } => Self::add_unique_sql(&new_unique),
            JsonStatement::RecreateIndex { new_index, .. } => Self::create_index_sql(&new_index),
            JsonStatement::RecreatePk { new_pk, .. } => Self::add_pk_sql(&new_pk),
            JsonStatement::RecreateCheck { new_check, .. } => Self::add_check_sql(&new_check),
            JsonStatement::RecreatePolicy { new_policy, .. } => {
                Self::create_policy_sql(&new_policy)
            }
            JsonStatement::AlterSequence {
                old_sequence,
                new_sequence,
            } => Self::alter_sequence_sql(&old_sequence, &new_sequence)
                .expect("alter sequence statement was prechecked"),
            JsonStatement::AlterRole { old_role, new_role } => {
                Self::alter_role_sql(&old_role, &new_role)
                    .expect("alter role statement was prechecked")
            }
            JsonStatement::RecreateEnum {
                new_enum,
                columns,
                restore,
                ..
            } => Self::recreate_enum_sql(&new_enum, &columns, &restore),
        }
    }

    fn create_index_sql(index: &Index) -> String {
        index.create_index_sql()
    }

    fn create_view_sql(view: &View) -> String {
        view.create_view_sql()
    }

    fn drop_view_sql(view: &View) -> String {
        let mat = if view.materialized {
            "MATERIALIZED "
        } else {
            ""
        };
        format!(
            "DROP {}VIEW {};",
            mat,
            Self::qualified_name(&view.schema, &view.name)
        )
    }

    /// The integer type behind a serial pseudo-type (`serial` → `integer`);
    /// `None` for other types.
    fn serial_base_type(sql_type: &str) -> Option<&'static str> {
        use super::grammar::PgTypeCategory;
        match PgTypeCategory::from_sql_type(sql_type) {
            PgTypeCategory::Serial => Some("integer"),
            PgTypeCategory::BigSerial => Some("bigint"),
            PgTypeCategory::SmallSerial => Some("smallint"),
            _ => None,
        }
    }

    /// The sequence `PostgreSQL` creates for a serial column.
    fn serial_sequence_name(column: &Column) -> String {
        Self::qualified_name(
            &column.schema,
            &format!("{}_{}_seq", column.table, column.name),
        )
    }

    /// `command` and `options` around the name of the sequence of `column`,
    /// which stays the same when its table or column is renamed.
    fn serial_sequence_sql(command: &str, column: &Column, options: &str) -> String {
        let sequence = format!(
            "pg_get_serial_sequence({}, {})",
            Self::quote_literal(&Self::qualified_name(&column.schema, &column.table)),
            Self::quote_literal(&column.name)
        );
        let options = if options.is_empty() {
            String::new()
        } else {
            format!(" || ' {options}'")
        };
        format!("DO $$ BEGIN EXECUTE '{command} ' || {sequence}{options}; END $$;")
    }

    /// Whether PostgreSQL can give the default of `from` the type of `to`: it
    /// has to have an assignment cast.
    fn default_follows(from: &Column, to: &Column) -> bool {
        use super::grammar::PgTypeCategory as Category;
        let is_number = |category| {
            matches!(
                category,
                Category::SmallInt
                    | Category::Integer
                    | Category::BigInt
                    | Category::Numeric
                    | Category::Real
                    | Category::DoublePrecision
            )
        };
        let from_type = Category::from_sql_type(&from.sql_type);
        let to_type = Category::from_sql_type(&to.sql_type);
        from.dimensions == to.dimensions
            && (matches!(to_type, Category::Text | Category::Varchar | Category::Char)
                || is_number(from_type) && is_number(to_type)
                || from_type == to_type && from_type != Category::Custom)
    }

    /// `ALTER TABLE ... ALTER COLUMN` statements for one changed column
    /// (drizzle-kit `alter_column`): type (enum-to-enum through text, serial
    /// pseudo-types expanded into their sequence, default dropped and put
    /// back around an enum conversion), NOT NULL, default, generated
    /// expression, identity, collation and comment.
    #[allow(clippy::too_many_lines)]
    fn alter_column_sql(
        from: &Column,
        to: &Column,
        was_enum: bool,
        is_enum: bool,
        diff: &HashMap<String, serde_json::Value>,
    ) -> Vec<String> {
        let table_key = Self::qualified_name(&to.schema, &to.table);
        let column = Self::quote_ident(&to.name);
        let alter =
            |clause: &str| format!("ALTER TABLE {table_key} ALTER COLUMN {column} {clause};");
        let mut stmts = Vec::new();

        let identity_changed = diff.contains_key("identity")
            && !super::grammar::PgTypeCategory::from_sql_type(&to.sql_type).is_serial();
        // An identity column rejects a new default and most type changes, so
        // dropping the identity comes before everything else.
        let loses_identity = from.identity.is_some() && to.identity.is_none();
        if loses_identity && diff.contains_key("identity") {
            stmts.push(alter("DROP IDENTITY"));
        }

        let type_changed = diff.contains_key("type");
        let collate_changed = diff.contains_key("collate");
        // PostgreSQL casts a default only where it would cast an assigned value:
        // drop it, convert, then set the new one.
        let recreate_default = type_changed
            && from.default.is_some()
            && (is_enum || was_enum || !Self::default_follows(from, to));
        if recreate_default {
            stmts.push(alter("DROP DEFAULT"));
        }

        if type_changed || collate_changed {
            let from_serial = Self::serial_base_type(&from.sql_type);
            let to_serial = Self::serial_base_type(&to.sql_type);
            let mut target = to.clone();
            if let Some(base) = to_serial {
                target.sql_type = base.into();
            }
            let type_sql = Self::column_type_sql(&target);
            let from_base = from_serial.map_or_else(
                || super::collection::normalize_column_type_for_compare(from),
                ToString::to_string,
            );
            let base_changed = type_changed
                && (from_base != super::collection::normalize_column_type_for_compare(&target)
                    || was_enum != is_enum
                    || diff.contains_key("typeSchema"));

            match (from_serial, to_serial) {
                // serial -> plain integer: the column stops owning its
                // sequence.
                (Some(_), None) => {
                    if !recreate_default {
                        stmts.push(alter("DROP DEFAULT"));
                    }
                    stmts.push(Self::serial_sequence_sql("DROP SEQUENCE", to, ""));
                }
                // plain integer -> serial: create and attach the sequence.
                (None, Some(base)) => {
                    let sequence = Self::serial_sequence_name(to);
                    stmts.push(format!("CREATE SEQUENCE {sequence} AS {base};"));
                    stmts.push(alter(&format!(
                        "SET DEFAULT nextval({})",
                        Self::quote_literal(&sequence)
                    )));
                    stmts.push(format!(
                        "ALTER SEQUENCE {sequence} OWNED BY {table_key}.{column};"
                    ));
                }
                _ => {}
            }

            if base_changed || collate_changed {
                // Without `COLLATE` the new type has its default collation.
                let collate = to.collate.as_deref();
                let collate = collate.or_else(|| collate_changed.then_some("default"));
                let collate = collate.map_or_else(String::new, |collate| {
                    format!(" COLLATE {}", Self::quote_ident(collate))
                });
                // A generated column's values come from its expression;
                // PostgreSQL rejects USING for it.
                let using = if !base_changed || to.generated.is_some() {
                    String::new()
                } else if was_enum && is_enum {
                    format!(" USING {column}::text::{type_sql}")
                } else {
                    format!(" USING {column}::{type_sql}")
                };
                stmts.push(alter(&format!("SET DATA TYPE {type_sql}{collate}{using}")));
            }

            // serial <-> bigserial/smallserial: the owned sequence follows
            // the column's integer width.
            if let (Some(old_base), Some(new_base)) = (from_serial, to_serial)
                && old_base != new_base
            {
                stmts.push(Self::serial_sequence_sql(
                    "ALTER SEQUENCE",
                    to,
                    &format!("AS {new_base}"),
                ));
            }

            if recreate_default && let Some(default) = &to.default {
                stmts.push(alter(&format!("SET DEFAULT {default}")));
            }
        }

        if diff.contains_key("notNull") {
            stmts.push(alter(if to.not_null {
                "SET NOT NULL"
            } else {
                "DROP NOT NULL"
            }));
        }

        if diff.contains_key("default") && !recreate_default {
            if let Some(default) = &to.default {
                stmts.push(alter(&format!("SET DEFAULT {default}")));
            } else if !type_changed
                || [from, to]
                    .iter()
                    .all(|c| Self::serial_base_type(&c.sql_type).is_none())
            {
                // (The type change above dropped a serial column's default, or
                // set the one of a column that becomes serial.)
                stmts.push(alter("DROP DEFAULT"));
            }
        }

        if identity_changed {
            let old_identity = diff
                .get("identity")
                .and_then(|change| change.get("from"))
                .filter(|from| !from.is_null());
            match (&to.identity, old_identity) {
                // None -> Some: ADD GENERATED ... AS IDENTITY.
                (Some(id), None) => {
                    if let Some(identity_sql) = Self::identity_sql(to, id) {
                        stmts.push(alter(&format!("ADD{identity_sql}")));
                    }
                }
                // Some -> Some: ALTER COLUMN ... SET GENERATED / SET <option>.
                // `ADD GENERATED` on an existing identity column is invalid.
                (Some(_), Some(_)) => {
                    // Compare with unset options filled in: an option left
                    // at its default is not a change.
                    let normalized = super::collection::normalize_identity_options;
                    if let (Some(new), Some(old)) = (normalized(to), normalized(from))
                        && let Some(set_sql) = Self::identity_set_options_sql(&new, &old)
                    {
                        stmts.push(alter(&set_sql));
                    }
                }
                // Some -> None: DROP IDENTITY, emitted first above.
                (None, _) => {}
            }
        }

        if diff.contains_key("comment") {
            stmts.push(Self::comment_on_column_sql(
                &to.schema,
                &to.table,
                &to.name,
                to.comment.as_deref(),
            ));
        }

        stmts
    }

    fn create_role_sql(role: &super::ddl::Role) -> String {
        let mut sql = format!("CREATE ROLE {}", Self::quote_ident(&role.name));
        let options = Self::role_options(&Role::new(role.name.clone()), role);
        if !options.is_empty() {
            sql.push_str(" WITH ");
            sql.push_str(&options.join(" "));
        }
        sql.push(';');
        sql
    }

    fn create_policy_sql(policy: &super::ddl::Policy) -> String {
        policy.create_policy_sql()
    }

    fn add_fk_sql(fk: &ForeignKey) -> String {
        fk.add_fk_sql()
    }

    fn alter_table_sql(old: &Table, new: &Table) -> Option<String> {
        let mut stmts = Vec::new();
        let table_name = Self::qualified_name(&new.schema, &new.name);
        let old_unlogged = old.is_unlogged.unwrap_or(false);
        let new_unlogged = new.is_unlogged.unwrap_or(false);
        if old_unlogged != new_unlogged {
            let logged = if new_unlogged { "UNLOGGED" } else { "LOGGED" };
            stmts.push(format!("ALTER TABLE {table_name} SET {logged};"));
        }

        if old.tablespace.as_deref() != new.tablespace.as_deref() {
            let tablespace = new.tablespace.as_deref().unwrap_or("pg_default");
            stmts.push(format!(
                "ALTER TABLE {table_name} SET TABLESPACE {};",
                Self::quote_ident(tablespace)
            ));
        }

        if old.comment.as_deref() != new.comment.as_deref() {
            stmts.push(Self::comment_on_table_sql(
                &new.schema,
                &new.name,
                new.comment.as_deref(),
            ));
        }

        if stmts.is_empty() {
            None
        } else {
            Some(stmts.join("\n"))
        }
    }
}

/// Topological sort tables for CREATE: referenced tables come first. Ties
/// keep the order of `table_keys` (the schema's declaration order), so the
/// output is deterministic.
fn topological_sort_tables_for_create(
    table_keys: &[String],
    diff: &[EntityDiff],
) -> CreateTableOrder {
    if table_keys.len() <= 1 {
        return CreateTableOrder {
            ordered: table_keys.to_vec(),
            cycle_tables: HashSet::new(),
        };
    }

    let table_set: HashSet<&String> = table_keys.iter().collect();

    let mut dependencies: HashMap<&str, HashSet<String>> = HashMap::new();
    for d in diff
        .iter()
        .filter(|d| d.kind == EntityKind::ForeignKey && d.diff_type == DiffType::Create)
    {
        if let Some(PostgresEntity::ForeignKey(fk)) = &d.right {
            let from_table = format!("{}.{}", fk.schema, fk.table);
            let to_table = format!("{}.{}", fk.schema_to, fk.table_to);
            if from_table != to_table
                && let (Some(from), true) =
                    (table_set.get(&from_table), table_set.contains(&to_table))
            {
                dependencies
                    .entry(from.as_str())
                    .or_default()
                    .insert(to_table);
            }
        }
    }

    let mut result = Vec::new();
    let mut remaining: Vec<&String> = table_keys.iter().collect();
    let mut satisfied: HashSet<String> = HashSet::new();
    let mut cycle_tables = HashSet::new();

    while !remaining.is_empty() {
        let (ready, blocked): (Vec<&String>, Vec<&String>) = remaining.iter().partition(|t| {
            dependencies
                .get(t.as_str())
                .is_none_or(|deps| deps.iter().all(|d| satisfied.contains(d)))
        });

        if ready.is_empty() {
            // Circular dependency: create remaining tables without their cycle FKs,
            // then add those constraints after all tables exist.
            cycle_tables = blocked.iter().map(|t| (*t).clone()).collect();
            result.extend(blocked.into_iter().cloned());
            break;
        }

        for t in ready {
            satisfied.insert(t.clone());
            result.push(t.clone());
        }
        remaining = blocked;
    }

    CreateTableOrder {
        ordered: result,
        cycle_tables,
    }
}

/// Topological sort tables for DROP: tables with FKs come first (reverse of create)
fn topological_sort_tables_for_drop(table_keys: &[String], diff: &[EntityDiff]) -> Vec<String> {
    // Dropped tables' FKs only appear as drop diffs; treat them as the
    // dependencies.
    let as_created: Vec<EntityDiff> = diff
        .iter()
        .filter(|d| d.kind == EntityKind::ForeignKey && d.diff_type == DiffType::Drop)
        .map(|d| EntityDiff {
            diff_type: DiffType::Create,
            kind: d.kind,
            name: d.name.clone(),
            changes: HashMap::new(),
            left: None,
            right: d.left.clone(),
        })
        .collect();
    let create_order = topological_sort_tables_for_create(table_keys, &as_created);
    create_order.ordered.into_iter().rev().collect()
}
