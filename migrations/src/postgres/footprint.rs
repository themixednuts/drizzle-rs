//! drizzle-kit's migration footprints.
//!
//! A format 10 snapshot stores one footprint per statement of its
//! migration: the nodes the statement writes and reads. drizzle-kit's `check`
//! compares the footprints of two branches of the migration history, and two
//! branches conflict when one writes a node the other reads or writes. This
//! module follows drizzle-kit's `dialects/postgres/commutativity.ts`
//! (`buildFootprint`), statement type by statement type.
//!
//! Every object has three nodes: `s|` (itself, written by every change of
//! it), `n|` (its name, written by a create, drop, rename or move, read by
//! SQL that names it) and `e|` (its existence, written by a create or drop,
//! read by objects a drop takes with it).

use super::ddl::{
    CheckConstraint, Column, Enum, ForeignKey, Index, IndexColumn, Policy, PrimaryKey, Sequence,
    UniqueConstraint, View,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;

/// The footprint of one migration statement, as drizzle-kit stores it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Footprint {
    /// drizzle-kit's statement type, such as `create_table`.
    pub statement_type: &'static str,
    /// The kind of object and its names, outer to inner.
    pub statement_target: Vec<String>,
    /// The nodes the statement writes.
    pub writes: Vec<String>,
    /// The nodes the statement needs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reads: Option<Vec<String>>,
    /// The nodes several statements may write together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_writes: Option<Vec<String>>,
    /// The hash of an idempotent statement's SQL; the same change on two
    /// branches does not conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql_hash: Option<String>,
}

/// The policy roles PostgreSQL provides.
const BUILTIN_POLICY_ROLES: [&str; 4] = ["current_user", "current_role", "session_user", "public"];

pub(crate) fn is_serial_type(sql_type: &str) -> bool {
    ["serial", "bigserial", "smallserial"]
        .iter()
        .any(|serial| sql_type.eq_ignore_ascii_case(serial))
}

fn key(prefix: &str, kind: &str, path: &[&str]) -> String {
    format!("{prefix}|{kind}|{}", path.join("."))
}

fn this(kind: &str, path: &[&str]) -> String {
    key("s", kind, path)
}

fn name(kind: &str, path: &[&str]) -> String {
    key("n", kind, path)
}

fn exist(kind: &str, path: &[&str]) -> String {
    key("e", kind, path)
}

/// The names an object also takes in a namespace it shares with objects of
/// other kinds: tables, views, sequences and indexes are relations, tables,
/// views and enums are types, and constraints share their table's names. A
/// unique constraint also has an index of its name.
fn shared_names(kind: &str, path: &[&str]) -> Vec<String> {
    match kind {
        "tbl" | "view" => vec![name("rel", path), name("type", path)],
        "seq" | "idx" => vec![name("rel", path)],
        "enum" => vec![name("type", path)],
        "uq" => vec![name("con", path), name("rel", &[path[0], path[2]])],
        "ck" | "fk" => vec![name("con", path)],
        _ => Vec::new(),
    }
}

/// The names of a primary key: a table has one, so its node has none.
fn pk_names(schema: &str, table: &str, pk: &str) -> Vec<String> {
    shared_names("uq", &[schema, table, pk])
}

fn created(kind: &str, path: &[&str]) -> Vec<String> {
    let mut nodes = vec![this(kind, path), name(kind, path), exist(kind, path)];
    nodes.extend(shared_names(kind, path));
    nodes
}

fn endpoint(kind: &str, path: &[&str]) -> Vec<String> {
    let mut nodes = vec![this(kind, path), name(kind, path)];
    nodes.extend(shared_names(kind, path));
    nodes
}

fn under_table(schema: &str, table: &str) -> Vec<String> {
    vec![name("tbl", &[schema, table]), name("sch", &[schema])]
}

/// What DROP INDEX and ALTER INDEX need of the index's table: it exists in
/// its schema (their SQL does not name it).
fn index_home(schema: &str, table: &str) -> Vec<String> {
    vec![exist("tbl", &[schema, table]), name("sch", &[schema])]
}

fn column_enum(column: &Column) -> Vec<String> {
    match column.type_schema.as_deref() {
        Some(schema)
            if !schema.is_empty() && schema != "pg_catalog" && !column.sql_type.is_empty() =>
        {
            vec![name("enum", &[schema, &column.sql_type])]
        }
        _ => Vec::new(),
    }
}

fn index_columns(index: &Index, node: impl Fn(&str) -> String) -> Vec<String> {
    index
        .columns
        .iter()
        .filter_map(IndexColumn::key_column)
        .map(|column| node(&column.name))
        .collect()
}

fn uniqueness<S: AsRef<str>>(schema: &str, table: &str, columns: &[S]) -> String {
    let mut sorted: Vec<&str> = columns.iter().map(AsRef::as_ref).collect();
    sorted.sort_unstable();
    let mut path = vec![schema, table];
    path.extend(sorted);
    exist("uniqueness", &path)
}

fn index_uniqueness(index: &Index) -> Vec<String> {
    if index.is_unique
        && index.where_clause.is_none()
        && index.columns.iter().all(|column| !column.is_expression)
    {
        let columns: Vec<&str> = index.columns.iter().map(|c| c.value.as_ref()).collect();
        vec![uniqueness(&index.schema, &index.table, &columns)]
    } else {
        Vec::new()
    }
}

fn policy_roles(policy: &Policy) -> Vec<String> {
    policy
        .to
        .iter()
        .flatten()
        .filter(|role| !BUILTIN_POLICY_ROLES.contains(&role.as_ref()))
        .map(|role| name("role", &[role]))
        .collect()
}

fn target<S: AsRef<str>>(kind: &str, names: &[S]) -> Vec<String> {
    std::iter::once(kind.to_string())
        .chain(names.iter().map(|name| name.as_ref().to_string()))
        .collect()
}

fn strs<'a>(values: &'a [Cow<'static, str>]) -> Vec<&'a str> {
    values.iter().map(AsRef::as_ref).collect()
}

/// One footprint, before its SQL is known.
struct Planned {
    statement_type: &'static str,
    target: Vec<String>,
    writes: Vec<String>,
    reads: Option<Vec<String>>,
    shared_writes: Option<Vec<String>>,
    idempotent: bool,
}

impl Planned {
    fn new(statement_type: &'static str, target: Vec<String>, writes: Vec<String>) -> Self {
        Self {
            statement_type,
            target,
            writes,
            reads: None,
            shared_writes: None,
            idempotent: false,
        }
    }

    fn reads(mut self, reads: Vec<String>) -> Self {
        self.reads = Some(reads);
        self
    }

    fn shared(mut self, shared_writes: Vec<String>) -> Self {
        self.shared_writes = Some(shared_writes);
        self
    }

    fn idempotent(mut self, idempotent: bool) -> Self {
        self.idempotent = idempotent;
        self
    }

    fn with_sql(self, sqls: &[String]) -> Footprint {
        Footprint {
            statement_type: self.statement_type,
            statement_target: self.target,
            writes: self.writes,
            reads: self.reads,
            shared_writes: self.shared_writes,
            // 16 hex characters, as drizzle-kit keeps.
            sql_hash: self.idempotent.then(|| {
                let digest = Sha256::digest(sqls.join("\n").as_bytes());
                digest
                    .iter()
                    .take(8)
                    .map(|byte| format!("{byte:02x}"))
                    .collect()
            }),
        }
    }
}

/// A statement of drizzle-kit's, with the details its footprint needs.
pub(crate) enum KitStatement<'a> {
    CreateTable {
        schema: &'a str,
        name: &'a str,
        pk: Option<&'a str>,
        uniques: Vec<&'a str>,
        columns: Vec<&'a Column>,
    },
    DropTable {
        schema: &'a str,
        name: &'a str,
    },
    RenameTable {
        schema: &'a str,
        from: &'a str,
        to: &'a str,
    },
    AlterRls {
        schema: &'a str,
        name: &'a str,
        enabled: bool,
    },
    AddColumn(&'a Column),
    DropColumn(&'a Column),
    AlterColumn {
        from: &'a Column,
        to: &'a Column,
    },
    RecreateColumn(&'a Column),
    RenameColumn {
        schema: &'a str,
        table: &'a str,
        from: &'a str,
        to: &'a str,
    },
    CreateIndex(&'a Index),
    DropIndex(&'a Index),
    RecreateIndex {
        from: &'a Index,
        to: &'a Index,
    },
    RenameIndex {
        schema: &'a str,
        table: &'a str,
        from: &'a str,
        to: &'a str,
        columns: Vec<&'a str>,
    },
    AddPk(&'a PrimaryKey),
    DropPk(&'a PrimaryKey),
    AlterPk {
        from: &'a PrimaryKey,
        to: &'a PrimaryKey,
        deleted: bool,
    },
    CreateFk(&'a ForeignKey),
    RecreateFk(&'a ForeignKey),
    DropFk(&'a ForeignKey),
    AddUnique(&'a UniqueConstraint),
    DropUnique(&'a UniqueConstraint),
    AlterUnique {
        from: &'a UniqueConstraint,
        to: &'a UniqueConstraint,
    },
    AddCheck {
        check: &'a CheckConstraint,
        columns: Vec<String>,
    },
    DropCheck {
        check: &'a CheckConstraint,
        columns: Vec<String>,
    },
    AlterCheck {
        to: &'a CheckConstraint,
        new_columns: Vec<String>,
        old_columns: Vec<String>,
    },
    RenameConstraint {
        schema: &'a str,
        table: &'a str,
        from: &'a str,
        to: &'a str,
        kind: ConstraintKind,
        columns: Vec<String>,
    },
    CreateEnum(&'a Enum),
    DropEnum(&'a Enum),
    RenameEnum {
        schema: &'a str,
        from: &'a str,
        to: &'a str,
    },
    AlterEnum(&'a Enum),
    RecreateEnum {
        to: &'a Enum,
        columns: Vec<&'a Column>,
    },
    CreateSequence(&'a Sequence),
    DropSequence(&'a Sequence),
    AlterSequence(&'a Sequence),
    CreateView(&'a View),
    DropView(&'a View),
    AlterView(&'a View),
    RenameView {
        schema: &'a str,
        from: &'a str,
        to: &'a str,
    },
    CreateSchema(&'a str),
    DropSchema(&'a str),
    RenameSchema {
        from: &'a str,
        to: &'a str,
    },
    CreatePolicy(&'a Policy),
    AlterPolicy(&'a Policy),
    RecreatePolicy(&'a Policy),
    DropPolicy(&'a Policy),
    CreateRole(&'a str),
    AlterRole(&'a str),
    DropRole(&'a str),
}

/// The kind of constraint a `rename_constraint` renames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConstraintKind {
    PrimaryKey,
    Unique,
    Check,
    ForeignKey,
}

impl KitStatement<'_> {
    /// The statement's footprint, with the hash of `sqls` when the
    /// statement is idempotent.
    pub(crate) fn footprint(&self, sqls: &[String]) -> Footprint {
        self.plan().with_sql(sqls)
    }

    #[allow(clippy::too_many_lines)]
    fn plan(&self) -> Planned {
        match *self {
            // ---- tables ----
            Self::CreateTable {
                schema,
                name: table,
                pk,
                ref uniques,
                ref columns,
            } => {
                let mut writes = created("tbl", &[schema, table]);
                writes.extend(pk.map(|pk| name("rel", &[schema, pk])));
                writes.extend(uniques.iter().map(|unique| name("rel", &[schema, unique])));
                let mut reads = vec![name("sch", &[schema])];
                reads.extend(columns.iter().flat_map(|column| column_enum(column)));
                Planned::new("create_table", target("table", &[schema, table]), writes).reads(reads)
            }
            Self::DropTable {
                schema,
                name: table,
            } => Planned::new(
                "drop_table",
                target("table", &[schema, table]),
                created("tbl", &[schema, table]),
            )
            .reads(vec![name("sch", &[schema])]),
            Self::RenameTable { schema, from, to } => {
                let mut writes = endpoint("tbl", &[schema, from]);
                writes.extend(endpoint("tbl", &[schema, to]));
                Planned::new("rename_table", target("table", &[schema, from]), writes)
                    .reads(vec![name("sch", &[schema])])
            }
            Self::AlterRls {
                schema,
                name: table,
                enabled,
            } => {
                let mut writes = vec![this("rls", &[schema, table])];
                if !enabled {
                    writes.push(exist("rls", &[schema, table]));
                }
                Planned::new("alter_rls", target("table", &[schema, table]), writes)
                    .reads(under_table(schema, table))
                    .idempotent(true)
            }

            // ---- columns ----
            Self::AddColumn(column) => {
                let path = [&*column.schema, &*column.table, &*column.name];
                let mut reads = under_table(&column.schema, &column.table);
                reads.extend(column_enum(column));
                Planned::new("add_column", target("column", &path), created("col", &path))
                    .reads(reads)
            }
            Self::DropColumn(column) => {
                let path = [&*column.schema, &*column.table, &*column.name];
                Planned::new(
                    "drop_column",
                    target("column", &path),
                    created("col", &path),
                )
                .reads(under_table(&column.schema, &column.table))
            }
            Self::AlterColumn { from, to } => alter_column(from, to),
            Self::RecreateColumn(column) => {
                let path = [&*column.schema, &*column.table, &*column.name];
                let mut reads = under_table(&column.schema, &column.table);
                reads.extend(column_enum(column));
                Planned::new(
                    "recreate_column",
                    target("column", &path),
                    created("col", &path),
                )
                .reads(reads)
                .idempotent(true)
            }
            Self::RenameColumn {
                schema,
                table,
                from,
                to,
            } => {
                let mut writes = endpoint("col", &[schema, table, from]);
                writes.extend(endpoint("col", &[schema, table, to]));
                Planned::new(
                    "rename_column",
                    target("column", &[schema, table, from]),
                    writes,
                )
                .reads(under_table(schema, table))
            }

            // ---- indexes ----
            Self::CreateIndex(index) => {
                let mut reads = under_table(&index.schema, &index.table);
                reads.extend(index_columns(index, |c| {
                    name("col", &[&index.schema, &index.table, c])
                }));
                Planned::new(
                    "create_index",
                    target("index", &[&index.schema, &index.table, &index.name]),
                    created("idx", &[&index.schema, &index.name]),
                )
                .reads(reads)
            }
            Self::DropIndex(index) => {
                let key = index_uniqueness(index);
                let mut reads = if key.is_empty() {
                    index_home(&index.schema, &index.table)
                } else {
                    under_table(&index.schema, &index.table)
                };
                reads.extend(index_columns(index, |c| {
                    exist("col", &[&index.schema, &index.table, c])
                }));
                Planned::new(
                    "drop_index",
                    target("index", &[&index.schema, &index.table, &index.name]),
                    created("idx", &[&index.schema, &index.name]),
                )
                .reads(reads)
                .shared(key)
            }
            Self::RecreateIndex { from, to } => {
                let mut reads = under_table(&to.schema, &to.table);
                reads.extend(index_columns(to, |c| {
                    name("col", &[&to.schema, &to.table, c])
                }));
                Planned::new(
                    "recreate_index",
                    target("index", &[&to.schema, &to.table, &to.name]),
                    created("idx", &[&to.schema, &to.name]),
                )
                .reads(reads)
                .shared(index_uniqueness(from))
                .idempotent(true)
            }
            Self::RenameIndex {
                schema,
                table,
                from,
                to,
                ref columns,
            } => {
                let mut writes = endpoint("idx", &[schema, from]);
                writes.extend(endpoint("idx", &[schema, to]));
                let mut reads = index_home(schema, table);
                reads.extend(columns.iter().map(|c| exist("col", &[schema, table, c])));
                Planned::new(
                    "rename_index",
                    target("index", &[schema, table, from]),
                    writes,
                )
                .reads(reads)
            }

            // ---- primary keys ----
            Self::AddPk(pk) => {
                let mut writes = created("pk", &[&pk.schema, &pk.table]);
                writes.extend(pk_names(&pk.schema, &pk.table, &pk.name));
                let mut reads = under_table(&pk.schema, &pk.table);
                reads.extend(
                    pk.columns
                        .iter()
                        .map(|c| name("col", &[&pk.schema, &pk.table, c])),
                );
                Planned::new("add_pk", target("table", &[&pk.schema, &pk.table]), writes)
                    .reads(reads)
            }
            Self::DropPk(pk) => {
                let mut writes = created("pk", &[&pk.schema, &pk.table]);
                writes.extend(pk_names(&pk.schema, &pk.table, &pk.name));
                let mut reads = under_table(&pk.schema, &pk.table);
                reads.extend(
                    pk.columns
                        .iter()
                        .map(|c| exist("col", &[&pk.schema, &pk.table, c])),
                );
                Planned::new("drop_pk", target("table", &[&pk.schema, &pk.table]), writes)
                    .reads(reads)
                    .shared(vec![uniqueness(&pk.schema, &pk.table, &strs(&pk.columns))])
            }
            Self::AlterPk { from, to, deleted } => {
                let mut reads = under_table(&to.schema, &to.table);
                reads.extend(
                    to.columns
                        .iter()
                        .map(|c| name("col", &[&to.schema, &to.table, c])),
                );
                Planned::new(
                    "alter_pk",
                    target("table", &[&to.schema, &to.table]),
                    vec![this("pk", &[&to.schema, &to.table])],
                )
                .reads(reads)
                .shared(vec![uniqueness(
                    &to.schema,
                    &to.table,
                    &strs(&from.columns),
                )])
                .idempotent(!deleted)
            }

            // ---- foreign keys ----
            Self::CreateFk(fk) | Self::RecreateFk(fk) => {
                let mut reads = under_table(&fk.schema, &fk.table);
                reads.push(name("tbl", &[&fk.schema_to, &fk.table_to]));
                reads.push(name("sch", &[&fk.schema_to]));
                reads.extend(
                    fk.columns
                        .iter()
                        .map(|c| name("col", &[&fk.schema, &fk.table, c])),
                );
                reads.extend(
                    fk.columns_to
                        .iter()
                        .map(|c| name("col", &[&fk.schema_to, &fk.table_to, c])),
                );
                reads.push(uniqueness(
                    &fk.schema_to,
                    &fk.table_to,
                    &strs(&fk.columns_to),
                ));
                let recreate = matches!(self, Self::RecreateFk(_));
                Planned::new(
                    if recreate { "recreate_fk" } else { "create_fk" },
                    target("table", &[&fk.schema, &fk.table]),
                    created("fk", &[&fk.schema, &fk.table, &fk.name]),
                )
                .reads(reads)
                .idempotent(recreate)
            }
            Self::DropFk(fk) => {
                let mut reads = under_table(&fk.schema, &fk.table);
                reads.extend(
                    fk.columns
                        .iter()
                        .map(|c| exist("col", &[&fk.schema, &fk.table, c])),
                );
                Planned::new(
                    "drop_fk",
                    target("table", &[&fk.schema, &fk.table]),
                    created("fk", &[&fk.schema, &fk.table, &fk.name]),
                )
                .reads(reads)
            }

            // ---- unique constraints ----
            Self::AddUnique(unique) => {
                let mut reads = under_table(&unique.schema, &unique.table);
                reads.extend(
                    unique
                        .columns
                        .iter()
                        .map(|c| name("col", &[&unique.schema, &unique.table, c])),
                );
                Planned::new(
                    "add_unique",
                    target("table", &[&unique.schema, &unique.table]),
                    created("uq", &[&unique.schema, &unique.table, &unique.name]),
                )
                .reads(reads)
            }
            Self::DropUnique(unique) => {
                let mut reads = under_table(&unique.schema, &unique.table);
                reads.extend(
                    unique
                        .columns
                        .iter()
                        .map(|c| exist("col", &[&unique.schema, &unique.table, c])),
                );
                Planned::new(
                    "drop_unique",
                    target("table", &[&unique.schema, &unique.table]),
                    created("uq", &[&unique.schema, &unique.table, &unique.name]),
                )
                .reads(reads)
                .shared(vec![uniqueness(
                    &unique.schema,
                    &unique.table,
                    &strs(&unique.columns),
                )])
            }
            Self::AlterUnique { from, to } => {
                let mut reads = under_table(&to.schema, &to.table);
                reads.extend(
                    to.columns
                        .iter()
                        .map(|c| name("col", &[&to.schema, &to.table, c])),
                );
                reads.extend(
                    from.columns
                        .iter()
                        .map(|c| exist("col", &[&to.schema, &to.table, c])),
                );
                Planned::new(
                    "alter_unique",
                    target("table", &[&to.schema, &to.table]),
                    vec![this("uq", &[&to.schema, &to.table, &to.name])],
                )
                .reads(reads)
                .shared(vec![uniqueness(
                    &to.schema,
                    &to.table,
                    &strs(&from.columns),
                )])
                .idempotent(true)
            }

            // ---- check constraints ----
            Self::AddCheck { check, ref columns } => {
                let mut reads = under_table(&check.schema, &check.table);
                reads.extend(
                    columns
                        .iter()
                        .map(|c| name("col", &[&check.schema, &check.table, c])),
                );
                Planned::new(
                    "add_check",
                    target("table", &[&check.schema, &check.table]),
                    created("ck", &[&check.schema, &check.table, &check.name]),
                )
                .reads(reads)
            }
            Self::DropCheck { check, ref columns } => {
                let mut reads = under_table(&check.schema, &check.table);
                reads.extend(
                    columns
                        .iter()
                        .map(|c| exist("col", &[&check.schema, &check.table, c])),
                );
                Planned::new(
                    "drop_check",
                    target("table", &[&check.schema, &check.table]),
                    created("ck", &[&check.schema, &check.table, &check.name]),
                )
                .reads(reads)
            }
            Self::AlterCheck {
                to,
                ref new_columns,
                ref old_columns,
            } => {
                let mut reads = under_table(&to.schema, &to.table);
                reads.extend(
                    new_columns
                        .iter()
                        .map(|c| name("col", &[&to.schema, &to.table, c])),
                );
                reads.extend(
                    old_columns
                        .iter()
                        .map(|c| exist("col", &[&to.schema, &to.table, c])),
                );
                Planned::new(
                    "alter_check",
                    target("table", &[&to.schema, &to.table]),
                    vec![this("ck", &[&to.schema, &to.table, &to.name])],
                )
                .reads(reads)
                .idempotent(true)
            }
            Self::RenameConstraint {
                schema,
                table,
                from,
                to,
                kind,
                ref columns,
            } => {
                let mut reads = under_table(schema, table);
                reads.extend(columns.iter().map(|c| exist("col", &[schema, table, c])));
                let writes = match kind {
                    ConstraintKind::PrimaryKey => {
                        let mut writes = endpoint("pk", &[schema, table]);
                        writes.extend(pk_names(schema, table, from));
                        writes.extend(pk_names(schema, table, to));
                        writes
                    }
                    ConstraintKind::Unique | ConstraintKind::Check | ConstraintKind::ForeignKey => {
                        let node = match kind {
                            ConstraintKind::Unique => "uq",
                            ConstraintKind::Check => "ck",
                            _ => "fk",
                        };
                        let mut writes = endpoint(node, &[schema, table, from]);
                        writes.extend(endpoint(node, &[schema, table, to]));
                        writes
                    }
                };
                Planned::new(
                    "rename_constraint",
                    target("table", &[schema, table]),
                    writes,
                )
                .reads(reads)
            }

            // ---- enums ----
            Self::CreateEnum(e) | Self::DropEnum(e) => Planned::new(
                if matches!(self, Self::CreateEnum(_)) {
                    "create_enum"
                } else {
                    "drop_enum"
                },
                target("enum", &[&e.schema, &e.name]),
                created("enum", &[&e.schema, &e.name]),
            )
            .reads(vec![name("sch", &[&e.schema])]),
            Self::RenameEnum { schema, from, to } => {
                let mut writes = endpoint("enum", &[schema, from]);
                writes.extend(endpoint("enum", &[schema, to]));
                Planned::new("rename_enum", target("enum", &[schema, from]), writes)
                    .reads(vec![name("sch", &[schema])])
            }
            Self::AlterEnum(e) => Planned::new(
                "alter_enum",
                target("enum", &[&e.schema, &e.name]),
                vec![this("enum", &[&e.schema, &e.name])],
            )
            .reads(vec![name("sch", &[&e.schema])]),
            Self::RecreateEnum { to, ref columns } => {
                let mut writes = created("enum", &[&to.schema, &to.name]);
                for column in columns {
                    for property in ["type", "default"] {
                        writes.push(this(
                            "colprop",
                            &[&column.schema, &column.table, &column.name, property],
                        ));
                    }
                }
                let mut reads = vec![name("sch", &[&to.schema])];
                for column in columns {
                    reads.extend(under_table(&column.schema, &column.table));
                    reads.push(name("col", &[&column.schema, &column.table, &column.name]));
                }
                Planned::new(
                    "recreate_enum",
                    target("enum", &[&to.schema, &to.name]),
                    writes,
                )
                .reads(reads)
                .idempotent(true)
            }

            // ---- sequences ----
            Self::CreateSequence(s) | Self::DropSequence(s) => Planned::new(
                if matches!(self, Self::CreateSequence(_)) {
                    "create_sequence"
                } else {
                    "drop_sequence"
                },
                target("sequence", &[&s.schema, &s.name]),
                created("seq", &[&s.schema, &s.name]),
            )
            .reads(vec![name("sch", &[&s.schema])]),
            Self::AlterSequence(s) => Planned::new(
                "alter_sequence",
                target("sequence", &[&s.schema, &s.name]),
                vec![this("seq", &[&s.schema, &s.name])],
            )
            .reads(vec![name("sch", &[&s.schema])])
            .idempotent(true),

            // ---- views ----
            Self::CreateView(v) | Self::DropView(v) => Planned::new(
                if matches!(self, Self::CreateView(_)) {
                    "create_view"
                } else {
                    "drop_view"
                },
                target("view", &[&v.schema, &v.name]),
                created("view", &[&v.schema, &v.name]),
            )
            .reads(vec![name("sch", &[&v.schema])]),
            Self::AlterView(v) => Planned::new(
                "alter_view",
                target("view", &[&v.schema, &v.name]),
                vec![this("view", &[&v.schema, &v.name])],
            )
            .reads(vec![name("sch", &[&v.schema])])
            .idempotent(true),
            Self::RenameView { schema, from, to } => {
                let mut writes = endpoint("view", &[schema, from]);
                writes.extend(endpoint("view", &[schema, to]));
                Planned::new("rename_view", target("view", &[schema, from]), writes)
                    .reads(vec![name("sch", &[schema])])
            }

            // ---- schemas ----
            Self::CreateSchema(schema) => Planned::new(
                "create_schema",
                target("schema", &[schema]),
                created("sch", &[schema]),
            ),
            Self::DropSchema(schema) => Planned::new(
                "drop_schema",
                target("schema", &[schema]),
                created("sch", &[schema]),
            ),
            Self::RenameSchema { from, to } => {
                let mut writes = endpoint("sch", &[from]);
                writes.extend(endpoint("sch", &[to]));
                Planned::new("rename_schema", target("schema", &[from]), writes)
            }

            // ---- policies ----
            Self::CreatePolicy(policy) => {
                let mut reads = under_table(&policy.schema, &policy.table);
                reads.extend(policy_roles(policy));
                // Without row level security the policy has no effect.
                reads.push(exist("rls", &[&policy.schema, &policy.table]));
                Planned::new(
                    "create_policy",
                    target("table", &[&policy.schema, &policy.table]),
                    created("pol", &[&policy.schema, &policy.table, &policy.name]),
                )
                .reads(reads)
            }
            Self::AlterPolicy(policy) | Self::RecreatePolicy(policy) => {
                let mut reads = under_table(&policy.schema, &policy.table);
                reads.extend(policy_roles(policy));
                Planned::new(
                    if matches!(self, Self::AlterPolicy(_)) {
                        "alter_policy"
                    } else {
                        "recreate_policy"
                    },
                    target("table", &[&policy.schema, &policy.table]),
                    vec![this("pol", &[&policy.schema, &policy.table, &policy.name])],
                )
                .reads(reads)
                .idempotent(true)
            }
            Self::DropPolicy(policy) => Planned::new(
                "drop_policy",
                target("table", &[&policy.schema, &policy.table]),
                created("pol", &[&policy.schema, &policy.table, &policy.name]),
            )
            .reads(under_table(&policy.schema, &policy.table)),

            // ---- roles ----
            Self::CreateRole(role) => Planned::new(
                "create_role",
                target("role", &[role]),
                created("role", &[role]),
            ),
            Self::AlterRole(role) => Planned::new(
                "alter_role",
                target("role", &[role]),
                vec![this("role", &[role])],
            )
            .idempotent(true),
            Self::DropRole(role) => Planned::new(
                "drop_role",
                target("role", &[role]),
                created("role", &[role]),
            ),
        }
    }
}

/// `alter_column`: each property the SQL changes is a node of its own, so
/// changes of different properties of a column do not conflict.
fn alter_column(from: &Column, to: &Column) -> Planned {
    let type_changed = from.sql_type != to.sql_type
        || from.type_schema != to.type_schema
        || from.dimensions.unwrap_or(0) != to.dimensions.unwrap_or(0);
    let generated_changed = from.generated != to.generated;
    let identity_changed = from.identity != to.identity;
    let default_changed = from.default != to.default;
    let not_null_changed = from.not_null != to.not_null;

    let mut properties: Vec<&str> = Vec::new();
    let mut add = |property| {
        if !properties.contains(&property) {
            properties.push(property);
        }
    };
    if not_null_changed {
        add("notNull");
    }
    if default_changed {
        add("default");
    }
    if type_changed {
        add("type");
        add("default");
    }
    if generated_changed {
        add("generated");
        add("default");
    }
    if identity_changed {
        add("identity");
        add("default");
        add("notNull");
    }
    let path = [&*to.schema, &*to.table, &*to.name];
    let writes = properties
        .iter()
        .map(|property| this("colprop", &[path[0], path[1], path[2], property]))
        .collect();
    let mut reads = under_table(&to.schema, &to.table);
    reads.push(name("col", &path));
    if default_changed || type_changed || generated_changed || identity_changed {
        reads.extend(column_enum(to));
    }

    let was_serial = is_serial_type(&from.sql_type);
    let drops_sequence = was_serial && !is_serial_type(&to.sql_type);
    let to_serial = !was_serial && is_serial_type(&to.sql_type);
    let dimensions_from = from.dimensions.unwrap_or(0);
    let dimensions_to = to.dimensions.unwrap_or(0);
    let array_conversion =
        dimensions_from != dimensions_to && (dimensions_from == 0 || dimensions_to == 0);
    Planned::new("alter_column", target("column", &path), writes)
        .reads(reads)
        .idempotent(
            !drops_sequence
                && !to_serial
                && !generated_changed
                && !identity_changed
                && !array_conversion,
        )
}

/// The columns of the table a check expression names: its identifiers that
/// are real columns (drizzle-kit's `checkColumns`).
pub(crate) fn check_columns<'c>(
    value: &str,
    table_columns: impl IntoIterator<Item = &'c str>,
) -> Vec<String> {
    let names: Vec<&str> = table_columns.into_iter().collect();
    let mut found: Vec<String> = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find(|c: char| c == '"' || c.is_ascii_alphabetic() || c == '_') {
        rest = &rest[start..];
        let (identifier, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (&quoted[..end], &quoted[end + 1..]),
                None => break,
            }
        } else {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        };
        if names.contains(&identifier) && !found.iter().any(|f| f == identifier) {
            found.push(identifier.to_string());
        }
        rest = tail;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_table_footprint_matches_drizzle_kit() {
        let id = Column::new("public", "users", "id", "integer");
        let statement = KitStatement::CreateTable {
            schema: "public",
            name: "users",
            pk: Some("users_pkey"),
            uniques: vec!["users_email_key"],
            columns: vec![&id],
        };

        let footprint = statement.footprint(&["CREATE TABLE ...".to_string()]);

        assert_eq!(
            serde_json::to_value(&footprint).unwrap(),
            serde_json::json!({
                "statementType": "create_table",
                "statementTarget": ["table", "public", "users"],
                "writes": [
                    "s|tbl|public.users", "n|tbl|public.users", "e|tbl|public.users",
                    "n|rel|public.users", "n|type|public.users",
                    "n|rel|public.users_pkey", "n|rel|public.users_email_key",
                ],
                "reads": ["n|sch|public"],
            })
        );
    }

    #[test]
    fn idempotent_statements_carry_the_sql_hash() {
        let sequence = crate::postgres::ddl::Sequence::new("public", "s");

        let footprint = KitStatement::AlterSequence(&sequence)
            .footprint(&["ALTER SEQUENCE \"s\" INCREMENT BY 2;".to_string()]);

        let hash = footprint.sql_hash.expect("alter_sequence is idempotent");
        assert_eq!(hash.len(), 16);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn check_columns_reads_identifiers_that_are_columns() {
        let columns = check_columns(
            "length(\"full_name\") > 0 AND age >= 18 AND lower(nick) <> 'x'",
            ["full_name", "age", "id"],
        );

        assert_eq!(columns, ["full_name", "age"]);
    }
}
