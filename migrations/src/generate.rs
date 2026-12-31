//! Diff two schemas in memory and get the migration SQL.
//!
//! No file I/O and no CLI. Use [`diff`] / [`diff_with`] for two
//! [`Snapshot`]s, or [`diff_schemas`] / [`diff_schemas_with`] for two
//! [`Schema`] values. To write a migration folder, use
//! [`build::run`](crate::build::run) instead.
//!
//! # Examples
//!
//! Snapshot to snapshot:
//!
//! ```rust
//! use drizzle_migrations::{Snapshot, diff, parser::SchemaParser};
//! use drizzle_types::Dialect;
//!
//! let parsed = SchemaParser::parse(r#"
//!     #[SQLiteTable]
//!     pub struct Users {
//!         #[column(primary)]
//!         pub id: i64,
//!         pub name: String,
//!     }
//! "#);
//! let current = Snapshot::from_parse_result(&parsed, Dialect::SQLite);
//!
//! let plan = diff(&Snapshot::empty(Dialect::SQLite), &current)?;
//! assert_eq!(plan.statements.len(), 1);
//! assert!(plan.statements[0].starts_with("CREATE TABLE `users`"));
//! # Ok::<(), drizzle_migrations::MigrationError>(())
//! ```
//!
//! Schema to schema, with rename hints:
//!
//! ```rust,no_run
//! use drizzle_migrations::{DiffOptions, diff_schemas_with};
//! use drizzle_migrations::{Schema, Snapshot};
//! use drizzle_types::Dialect;
//!
//! # #[derive(Default)]
//! # struct V1;
//! # #[derive(Default)]
//! # struct V2;
//! # impl Schema for V1 {
//! #     fn to_snapshot(&self) -> Snapshot { Snapshot::empty(Dialect::SQLite) }
//! #     fn dialect(&self) -> Dialect { Dialect::SQLite }
//! # }
//! # impl Schema for V2 {
//! #     fn to_snapshot(&self) -> Snapshot { Snapshot::empty(Dialect::SQLite) }
//! #     fn dialect(&self) -> Dialect { Dialect::SQLite }
//! # }
//!
//! let generated = diff_schemas_with(
//!     &V1,
//!     &V2,
//!     &DiffOptions::new()
//!         .rename_table("users_old", "users")
//!         .rename_column("users", "full_name", "name")
//!         .strict_renames(true),
//! )?;
//!
//! if !generated.is_empty() {
//!     let _sql = generated.to_sql();
//! }
//! # Ok::<(), drizzle_migrations::MigrationError>(())
//! ```

use crate::mysql::collection::MySQLDDL;
use crate::postgres::collection::PostgresDDL;
use crate::postgres::footprint::{
    ConstraintKind as KitConstraintKind, Footprint, KitStatement, check_columns,
};
use crate::postgres::reconstruct::rename_delta;
use crate::renames::CreateHint;
use crate::schema::{Schema, Snapshot};
use crate::sqlite::collection::SQLiteDDL;
use crate::version::ORIGIN_UUID;
use crate::writer::MigrationError;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

/// The result of a diff: SQL statements, warnings, and the new snapshot.
#[derive(Clone, Debug)]
pub struct Plan {
    /// SQL statements for the migration.
    pub statements: Vec<String>,
    /// Warning messages emitted while planning the migration.
    pub warnings: Vec<String>,
    /// Schema snapshot after this migration is applied.
    pub snapshot: Snapshot,
    /// The tables and columns the statements drop. Each loses data when the
    /// database holds rows in it, which is why drizzle-kit's push asks first.
    pub data_loss: Vec<DataLoss>,
    /// What drizzle-kit's `PostgreSQL` snapshot stores beside the schema.
    kit: KitChange,
}

/// The rename deltas and statement footprints of a `PostgreSQL` diff, which
/// drizzle-kit's format 10 snapshot stores.
#[derive(Clone, Debug, Default)]
struct KitChange {
    renames: Vec<serde_json::Value>,
    footprints: Vec<Footprint>,
}

impl Plan {
    /// Writes [`snapshot`](Self::snapshot) to `folder/snapshot.json`, for a
    /// new migration folder in the migrations folder `out`, in the format
    /// drizzle-kit writes.
    ///
    /// A `PostgreSQL` snapshot is drizzle-kit's format 10: a base snapshot
    /// holding the whole schema for the first migration, otherwise a diff
    /// snapshot holding the changes from the migrations it follows, read
    /// from `out`, with the footprints of its statements that drizzle-kit's
    /// conflict check reads.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if a file cannot be read or written, or a
    /// `PostgreSQL` snapshot in `out` is of a format older than 9 (upgrade
    /// the folder first, as `drizzle up` does).
    pub fn save_snapshot(&self, out: &std::path::Path, folder: &std::path::Path) -> io::Result<()> {
        let Snapshot::Postgres(snapshot) = &self.snapshot else {
            return self.snapshot.save(&folder.join("snapshot.json"));
        };
        let document = crate::postgres::reconstruct::kit_document(
            out,
            snapshot,
            &self.kit.renames,
            &self.kit.footprints,
        )?;
        let json = serde_json::to_string_pretty(&document).map_err(io::Error::other)?;
        std::fs::create_dir_all(folder)?;
        std::fs::write(folder.join("snapshot.json"), json)
    }
}

/// A table or column a [`Plan`] drops, under the name it has before the plan
/// runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLoss {
    /// PostgreSQL schema or MySQL database; `None` for SQLite and an
    /// unqualified MySQL table.
    pub schema: Option<String>,
    /// The table dropped, or the table the column is dropped from.
    pub table: String,
    /// The dropped column, or `None` when the whole table is dropped.
    pub column: Option<String>,
}

impl DataLoss {
    /// A query returning one integer: the rows of a dropped table, or the
    /// rows where a dropped column is not NULL.
    #[must_use]
    pub fn count_sql(&self, dialect: drizzle_types::Dialect) -> String {
        let quote = |ident: &str| match dialect {
            drizzle_types::Dialect::MySQL => format!("`{}`", ident.replace('`', "``")),
            drizzle_types::Dialect::SQLite | drizzle_types::Dialect::PostgreSQL => {
                format!("\"{}\"", ident.replace('"', "\"\""))
            }
        };
        let table = match &self.schema {
            Some(schema) => format!("{}.{}", quote(schema), quote(&self.table)),
            None => quote(&self.table),
        };
        match &self.column {
            Some(column) => format!(
                "SELECT COUNT(*) FROM {table} WHERE {} IS NOT NULL",
                quote(column)
            ),
            None => format!("SELECT COUNT(*) FROM {table}"),
        }
    }
}

impl std::fmt::Display for DataLoss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = if self.column.is_some() {
            "column"
        } else {
            "table"
        };
        write!(f, "{kind} `")?;
        if let Some(schema) = &self.schema {
            write!(f, "{schema}.")?;
        }
        write!(f, "{}", self.table)?;
        if let Some(column) = &self.column {
            write!(f, ".{column}")?;
        }
        f.write_str("`")
    }
}

/// The schema or database of a table, and its name.
type TableName = (Option<String>, String);

/// The tables of a snapshot, and the columns that hold its data: all but the
/// generated ones, whose values follow from the others.
struct DataShape {
    tables: Vec<TableName>,
    columns: Vec<(TableName, String)>,
}

impl From<&SQLiteDDL> for DataShape {
    fn from(ddl: &SQLiteDDL) -> Self {
        let tables = ddl.tables.list().iter();
        let columns = ddl.columns.list().iter().filter(|c| c.generated.is_none());
        Self {
            tables: tables.map(|t| (None, t.name.to_string())).collect(),
            columns: columns
                .map(|c| ((None, c.table.to_string()), c.name.to_string()))
                .collect(),
        }
    }
}

impl From<&PostgresDDL> for DataShape {
    fn from(ddl: &PostgresDDL) -> Self {
        let table = |schema: &str, name: &str| (Some(schema.to_string()), name.to_string());
        let tables = ddl.tables.list().iter();
        let columns = ddl.columns.list().iter().filter(|c| c.generated.is_none());
        Self {
            tables: tables.map(|t| table(&t.schema, &t.name)).collect(),
            columns: columns
                .map(|c| (table(&c.schema, &c.table), c.name.to_string()))
                .collect(),
        }
    }
}

impl From<&MySQLDDL> for DataShape {
    fn from(ddl: &MySQLDDL) -> Self {
        let table = |database: Option<&Cow<'static, str>>, name: &str| {
            (database.map(ToString::to_string), name.to_string())
        };
        let tables = ddl.tables.list().iter();
        let columns = ddl.columns.list().iter().filter(|c| c.generated.is_none());
        Self {
            tables: tables
                .map(|t| table(t.database.as_ref(), &t.name))
                .collect(),
            columns: columns
                .map(|c| (table(c.database.as_ref(), &c.table), c.name.to_string()))
                .collect(),
        }
    }
}

impl DataShape {
    /// What `current` no longer has. `renamed` is `self` after the renames of
    /// the diff, with everything in the same order.
    fn lost_in(self, renamed: &Self, current: &Self) -> Vec<DataLoss> {
        debug_assert_eq!(self.tables.len(), renamed.tables.len());
        debug_assert_eq!(self.columns.len(), renamed.columns.len());
        let current_tables: HashSet<_> = current.tables.iter().collect();
        let current_columns: HashSet<_> = current.columns.iter().collect();
        let tables = self
            .tables
            .into_iter()
            .zip(&renamed.tables)
            .filter(|(_, table)| !current_tables.contains(table))
            .map(|((schema, table), _)| DataLoss {
                schema,
                table,
                column: None,
            });
        let columns = self
            .columns
            .into_iter()
            .zip(&renamed.columns)
            .filter(|(_, column)| {
                current_tables.contains(&column.0) && !current_columns.contains(column)
            })
            .map(|(((schema, table), column), _)| DataLoss {
                schema,
                table,
                column: Some(column),
            });
        tables.chain(columns).collect()
    }
}

impl Plan {
    /// Returns `true` when every statement is blank (nothing to run).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
            || self
                .statements
                .iter()
                .all(|statement| statement.trim().is_empty())
    }

    /// Joins the statements with `--> statement-breakpoint` lines, the format
    /// used in `migration.sql`.
    #[must_use]
    pub fn to_sql(&self) -> String {
        self.statements.join("\n--> statement-breakpoint\n")
    }

    /// Writes [`to_sql`](Self::to_sql) to `writer`.
    ///
    /// # Errors
    ///
    /// Returns the underlying [`io::Error`] if writing to `writer` fails.
    pub fn write(&self, writer: impl Write) -> io::Result<()> {
        let mut writer = writer;
        writer.write_all(self.to_sql().as_bytes())
    }
}

/// Answers to the rename-or-create questions of a diff.
///
/// A diff never guesses a rename. A dropped schema, enum, table or column with
/// a created one of the same kind beside it is an error until a hint here says
/// which it is (see [`diff_with`]). An index, constraint or view without a hint
/// is dropped and created. The exception is a PostgreSQL index, unique
/// constraint or primary key whose name goes to another table, which is
/// renamed. Usually built through [`DiffOptions`]'s `rename_*` methods.
///
/// [`RenameQuestion::answer`](crate::RenameQuestion::answer) records an answer
/// to a [`rename_questions`](crate::rename_questions) question here: a rename as
/// a `rename_*` hint, "create" as a [`CreateHint`] in
/// [`creates`](Self::creates).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameHints {
    /// PostgreSQL schema renames. A MySQL diff with one is an error, because
    /// MySQL migrations stay in one database.
    pub schema_renames: Vec<SchemaRenameHint>,
    /// PostgreSQL enum renames (`ALTER TYPE ... RENAME TO`).
    pub enum_renames: Vec<EnumRenameHint>,
    /// Table renames.
    pub table_renames: Vec<TableRenameHint>,
    /// Column renames.
    pub column_renames: Vec<ColumnRenameHint>,
    /// PostgreSQL index renames (`ALTER INDEX ... RENAME TO`).
    pub index_renames: Vec<IndexRenameHint>,
    /// PostgreSQL constraint renames (`ALTER TABLE ... RENAME CONSTRAINT`).
    pub constraint_renames: Vec<ConstraintRenameHint>,
    /// View renames.
    pub view_renames: Vec<ViewRenameHint>,
    /// Entities declared newly created rather than renamed, so
    /// [`rename_questions`](crate::rename_questions) stops asking about them
    /// and [`diff_with`] creates them.
    pub creates: Vec<CreateHint>,
}

impl RenameHints {
    /// Creates an empty set of hints.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a PostgreSQL enum rename in the default schema (`public`).
    #[must_use]
    pub fn rename_enum(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.enum_renames.push(EnumRenameHint {
            schema: None,
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a PostgreSQL enum rename inside `schema`.
    #[must_use]
    pub fn rename_enum_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.enum_renames.push(EnumRenameHint {
            schema: Some(schema.into()),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a PostgreSQL index rename on `table` in the default schema
    /// (`public`).
    #[must_use]
    pub fn rename_index(
        mut self,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.index_renames.push(IndexRenameHint {
            schema: None,
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a PostgreSQL index rename on `schema.table`.
    #[must_use]
    pub fn rename_index_in(
        mut self,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.index_renames.push(IndexRenameHint {
            schema: Some(schema.into()),
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a PostgreSQL constraint rename on `table` in the default schema
    /// (`public`).
    #[must_use]
    pub fn rename_constraint(
        mut self,
        kind: ConstraintKind,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.constraint_renames.push(ConstraintRenameHint {
            kind,
            schema: None,
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a PostgreSQL constraint rename on `schema.table`.
    #[must_use]
    pub fn rename_constraint_in(
        mut self,
        kind: ConstraintKind,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.constraint_renames.push(ConstraintRenameHint {
            kind,
            schema: Some(schema.into()),
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Declares `entity` newly created, so
    /// [`rename_questions`](crate::rename_questions) no longer asks whether
    /// it was renamed.
    #[must_use]
    pub fn create(mut self, entity: CreateHint) -> Self {
        self.creates.push(entity);
        self
    }

    /// Adds a PostgreSQL schema rename.
    #[must_use]
    pub fn rename_schema(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.schema_renames.push(SchemaRenameHint {
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a table rename in the default schema.
    #[must_use]
    pub fn rename_table(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.table_renames.push(TableRenameHint {
            schema: None,
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a table rename inside `schema` (PostgreSQL schema or MySQL
    /// database).
    #[must_use]
    pub fn rename_table_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.table_renames.push(TableRenameHint {
            schema: Some(schema.into()),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a column rename on `table` in the default schema.
    #[must_use]
    pub fn rename_column(
        mut self,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.column_renames.push(ColumnRenameHint {
            schema: None,
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a column rename on `schema.table`.
    #[must_use]
    pub fn rename_column_in(
        mut self,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.column_renames.push(ColumnRenameHint {
            schema: Some(schema.into()),
            table: table.into(),
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a view rename in the default schema.
    #[must_use]
    pub fn rename_view(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.view_renames.push(ViewRenameHint {
            schema: None,
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Adds a view rename inside `schema`.
    #[must_use]
    pub fn rename_view_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.view_renames.push(ViewRenameHint {
            schema: Some(schema.into()),
            from: from.into(),
            to: to.into(),
        });
        self
    }
}

/// Renames the PostgreSQL schema `from` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaRenameHint {
    pub from: String,
    pub to: String,
}

/// Renames the table `from` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRenameHint {
    /// PostgreSQL schema or MySQL database; `None` for the default one.
    pub schema: Option<String>,
    pub from: String,
    pub to: String,
}

/// Renames the column `from` of `table` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnRenameHint {
    /// PostgreSQL schema or MySQL database; `None` for the default one.
    pub schema: Option<String>,
    pub table: String,
    pub from: String,
    pub to: String,
}

/// Renames the view `from` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewRenameHint {
    /// PostgreSQL schema or MySQL database; `None` for the default one.
    pub schema: Option<String>,
    pub from: String,
    pub to: String,
}

/// Renames the PostgreSQL enum type `from` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumRenameHint {
    /// PostgreSQL schema; `None` means `public`.
    pub schema: Option<String>,
    pub from: String,
    pub to: String,
}

/// Renames the PostgreSQL index `from` of `table` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRenameHint {
    /// PostgreSQL schema; `None` means `public`.
    pub schema: Option<String>,
    pub table: String,
    pub from: String,
    pub to: String,
}

/// The kind of constraint a [`ConstraintRenameHint`] renames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ConstraintKind {
    /// Unique constraint.
    Unique,
    /// Check constraint.
    Check,
    /// Primary key.
    PrimaryKey,
    /// Foreign key.
    ForeignKey,
}

/// Renames the PostgreSQL constraint `from` of `table` to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstraintRenameHint {
    pub kind: ConstraintKind,
    /// PostgreSQL schema; `None` means `public`.
    pub schema: Option<String>,
    pub table: String,
    pub from: String,
    pub to: String,
}

/// Generation options for [`diff_with`] and [`diff_schemas_with`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Answers to the rename-or-create questions: renames, and entities
    /// declared created.
    pub renames: RenameHints,
    /// When `true`, a hint that cannot be applied (unknown object, invalid
    /// name, unsupported for the dialect) is an error instead of being skipped.
    pub strict_renames: bool,
    /// Typed data movement for SQLite table rebuilds, bound to the exact
    /// predecessor snapshot.
    pub sqlite_rebuild_data: Option<crate::sqlite::SQLiteRebuildDataPlanRegistry>,
    /// The defaults of the live MySQL database, for a push. An error for other
    /// dialects.
    pub mysql_catalog_defaults: Option<crate::mysql::MySQLCatalogDefaults>,
}

impl DiffOptions {
    /// Creates default options: no hints, non-strict.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// See [`RenameHints::rename_enum`].
    #[must_use]
    pub fn rename_enum(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.renames = self.renames.rename_enum(from, to);
        self
    }

    /// See [`RenameHints::rename_enum_in`].
    #[must_use]
    pub fn rename_enum_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_enum_in(schema, from, to);
        self
    }

    /// See [`RenameHints::rename_index`].
    #[must_use]
    pub fn rename_index(
        mut self,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_index(table, from, to);
        self
    }

    /// See [`RenameHints::rename_index_in`].
    #[must_use]
    pub fn rename_index_in(
        mut self,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_index_in(schema, table, from, to);
        self
    }

    /// See [`RenameHints::rename_constraint`].
    #[must_use]
    pub fn rename_constraint(
        mut self,
        kind: ConstraintKind,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_constraint(kind, table, from, to);
        self
    }

    /// See [`RenameHints::rename_constraint_in`].
    #[must_use]
    pub fn rename_constraint_in(
        mut self,
        kind: ConstraintKind,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self
            .renames
            .rename_constraint_in(kind, schema, table, from, to);
        self
    }

    /// See [`RenameHints::create`].
    #[must_use]
    pub fn create(mut self, entity: CreateHint) -> Self {
        self.renames = self.renames.create(entity);
        self
    }

    /// Replaces all rename hints with `renames`.
    #[must_use]
    pub fn with_renames(mut self, renames: RenameHints) -> Self {
        self.renames = renames;
        self
    }

    /// Sets [`strict_renames`](Self::strict_renames).
    #[must_use]
    pub const fn strict_renames(mut self, strict: bool) -> Self {
        self.strict_renames = strict;
        self
    }

    /// Attaches one SQLite rebuild-data plan.
    #[must_use]
    pub fn sqlite_rebuild_data(mut self, plan: crate::sqlite::SQLiteRebuildDataPlan) -> Self {
        self.sqlite_rebuild_data = Some(crate::sqlite::SQLiteRebuildDataPlanRegistry::single(plan));
        self
    }

    /// Attaches a registry of SQLite rebuild-data plans.
    #[must_use]
    pub fn sqlite_rebuild_data_registry(
        mut self,
        registry: crate::sqlite::SQLiteRebuildDataPlanRegistry,
    ) -> Self {
        self.sqlite_rebuild_data = Some(registry);
        self
    }

    /// Sets live MySQL catalog defaults (for push planning only).
    #[must_use]
    pub fn mysql_catalog_defaults(mut self, defaults: crate::mysql::MySQLCatalogDefaults) -> Self {
        self.mysql_catalog_defaults = Some(defaults);
        self
    }

    /// See [`RenameHints::rename_schema`].
    #[must_use]
    pub fn rename_schema(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.renames = self.renames.rename_schema(from, to);
        self
    }

    /// See [`RenameHints::rename_table`].
    #[must_use]
    pub fn rename_table(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.renames = self.renames.rename_table(from, to);
        self
    }

    /// See [`RenameHints::rename_table_in`].
    #[must_use]
    pub fn rename_table_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_table_in(schema, from, to);
        self
    }

    /// See [`RenameHints::rename_column`].
    #[must_use]
    pub fn rename_column(
        mut self,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_column(table, from, to);
        self
    }

    /// See [`RenameHints::rename_column_in`].
    #[must_use]
    pub fn rename_column_in(
        mut self,
        schema: impl Into<String>,
        table: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_column_in(schema, table, from, to);
        self
    }

    /// See [`RenameHints::rename_view`].
    #[must_use]
    pub fn rename_view(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.renames = self.renames.rename_view(from, to);
        self
    }

    /// See [`RenameHints::rename_view_in`].
    #[must_use]
    pub fn rename_view_in(
        mut self,
        schema: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.renames = self.renames.rename_view_in(schema, from, to);
        self
    }
}

/// Diffs two snapshots and returns the migration [`Plan`].
///
/// Both snapshots must use the same dialect. When nothing changed, the plan
/// has no statements ([`Plan::is_empty`]). No file I/O.
///
/// To write a migration folder (`./drizzle/<tag>/...`), use
/// [`build::run`](crate::build::run).
///
/// # Examples
///
/// ```rust
/// use drizzle_migrations::{Snapshot, diff};
/// use drizzle_types::Dialect;
///
/// let plan = diff(&Snapshot::empty(Dialect::SQLite), &Snapshot::empty(Dialect::SQLite))?;
/// assert!(plan.is_empty());
/// # Ok::<(), drizzle_migrations::MigrationError>(())
/// ```
///
/// # Errors
///
/// Returns [`MigrationError::DialectMismatch`] if the two snapshots use
/// different dialects, [`MigrationError::UnansweredRenames`] if a possible
/// rename needs a hint (see [`diff_with`]), or a
/// [`MigrationError::ConfigError`] if snapshot validation or SQL rendering
/// fails.
pub fn diff(prev: &Snapshot, current: &Snapshot) -> Result<Plan, MigrationError> {
    diff_with(prev, current, &DiffOptions::default())
}

/// Diffs two snapshots using `options` (rename hints, strict mode, etc.).
///
/// A diff never guesses a rename. When a schema, enum, table or column
/// disappears and another of the same kind appears in the same scope, the
/// snapshots alone cannot tell a rename from a drop plus a create, and the
/// wrong answer loses data. Unless a hint in `options` answers that
/// question, `diff_with` returns [`MigrationError::UnansweredRenames`],
/// whose message gives the hint for each answer. An unhinted index,
/// constraint or view is dropped and created, which loses nothing.
///
/// # Examples
///
/// ```rust
/// use drizzle_migrations::{DiffOptions, MigrationError, Snapshot, diff_with, parser::SchemaParser};
/// use drizzle_types::Dialect;
///
/// let snapshot = |src: &str| {
///     Snapshot::from_parse_result(&SchemaParser::parse(src), Dialect::SQLite)
/// };
/// let v1 = snapshot("#[SQLiteTable] pub struct Users { #[column(primary)] pub id: i64, pub name: String }");
/// let v2 = snapshot("#[SQLiteTable] pub struct Users { #[column(primary)] pub id: i64, pub full_name: String }");
///
/// // `name` went away and `full_name` appeared: a rename, or a new column?
/// let error = diff_with(&v1, &v2, &DiffOptions::new()).unwrap_err();
/// assert!(matches!(error, MigrationError::UnansweredRenames(_)));
/// assert!(error.to_string().contains(r#".rename_column("users", "name", "full_name")"#));
///
/// let plan = diff_with(&v1, &v2, &DiffOptions::new().rename_column("users", "name", "full_name"))?;
/// assert_eq!(plan.statements, ["ALTER TABLE `users` RENAME COLUMN `name` TO `full_name`;"]);
/// # Ok::<(), drizzle_migrations::MigrationError>(())
/// ```
///
/// # Errors
///
/// Returns [`MigrationError::DialectMismatch`] if the two snapshots use
/// different dialects, [`MigrationError::UnansweredRenames`] if a possible
/// rename has no hint, or a [`MigrationError::ConfigError`] if snapshot
/// validation, SQL rendering, or strict rename handling fails.
pub fn diff_with(
    prev: &Snapshot,
    current: &Snapshot,
    options: &DiffOptions,
) -> Result<Plan, MigrationError> {
    let unanswered = crate::rename_questions(prev, current, options)?
        .into_iter()
        .filter(|question| question.kind.holds_data())
        .collect::<Vec<_>>();
    if !unanswered.is_empty() {
        return Err(MigrationError::UnansweredRenames(unanswered));
    }
    let mut preserved_names = Vec::new();
    let mut kit = KitChange::default();
    let (statements, warnings, data_loss) = match (prev, current) {
        (Snapshot::SQLite(p), Snapshot::SQLite(c)) => {
            if options.mysql_catalog_defaults.is_some() {
                return Err(MigrationError::ConfigError(
                    "MySQL catalog defaults cannot be used for a SQLite migration".to_string(),
                ));
            }
            let mut prev_ddl = SQLiteDDL::from_entities(p.ddl.clone());
            let cur_ddl = crate::sqlite::collection::SQLiteDDL::from_entities(c.ddl.clone());
            let live = DataShape::from(&prev_ddl);
            let mut statements = apply_sqlite_rename_hints(&mut prev_ddl, &cur_ddl, options)?;
            let data_loss = live.lost_in(&(&prev_ddl).into(), &(&cur_ddl).into());
            let mut diff =
                crate::sqlite::diff::compute_migration_with_inference(&prev_ddl, &cur_ddl, false);
            crate::sqlite::rebuild_data::apply_rebuild_data_plan(
                prev.id(),
                &prev_ddl,
                &cur_ddl,
                &mut diff.statements,
                options.sqlite_rebuild_data.as_ref(),
            )
            .map_err(MigrationError::ConfigError)?;
            diff.sql_statements =
                crate::sqlite::statements::from_json(diff.statements.clone()).sql_statements;
            statements.extend(diff.sql_statements);
            (statements, diff.warnings, data_loss)
        }
        (Snapshot::Postgres(p), Snapshot::Postgres(c)) => {
            if options.mysql_catalog_defaults.is_some() {
                return Err(MigrationError::ConfigError(
                    "MySQL catalog defaults cannot be used for a PostgreSQL migration".to_string(),
                ));
            }
            if options.sqlite_rebuild_data.is_some() {
                return Err(MigrationError::ConfigError(
                    "SQLite rebuild-data plan cannot be used for a PostgreSQL migration"
                        .to_string(),
                ));
            }
            let mut prev_ddl = PostgresDDL::from_entities(p.ddl.clone());
            let cur_ddl = PostgresDDL::from_entities(c.ddl.clone());
            let live = DataShape::from(&prev_ddl);
            let renames = apply_postgres_rename_hints(&mut prev_ddl, &cur_ddl, options)?;
            let data_loss = live.lost_in(&(&prev_ddl).into(), &(&cur_ddl).into());
            let diff = crate::postgres::diff::compute_migration_after(
                &prev_ddl,
                &cur_ddl,
                renames.applied,
            );
            let mut statements = renames.statements;
            statements.extend(diff.sql_statements);
            preserved_names = diff.preserved_names;
            kit.renames = renames.deltas;
            kit.footprints = renames.footprints;
            kit.footprints.extend(diff.footprints);
            (statements, diff.warnings, data_loss)
        }
        (Snapshot::MySQL(p), Snapshot::MySQL(c)) => {
            if options.sqlite_rebuild_data.is_some() {
                return Err(MigrationError::ConfigError(
                    "SQLite rebuild-data plan cannot be used for a MySQL migration".to_string(),
                ));
            }
            if !options.renames.schema_renames.is_empty() {
                return Err(MigrationError::ConfigError(
                    "MySQL migration scope is a selected database; database rename hints are not supported"
                        .to_string(),
                ));
            }
            let prev_ddl = MySQLDDL::try_from_entities(p.ddl.clone())
                .map_err(|error| MigrationError::ConfigError(error.to_string()))?;
            let cur_ddl = MySQLDDL::try_from_entities(c.ddl.clone())
                .map_err(|error| MigrationError::ConfigError(error.to_string()))?;
            let mysql_options = mysql_diff_options(options)?;
            let diff =
                crate::mysql::diff::compute_migration_with(&prev_ddl, &cur_ddl, &mysql_options)
                    .map_err(|error| MigrationError::ConfigError(error.to_string()))?;
            let (renamed, cur_ddl) = crate::mysql::diff::apply_rename_hints_for_questions(
                &prev_ddl,
                &cur_ddl,
                &mysql_options,
            )
            .map_err(|error| MigrationError::ConfigError(error.to_string()))?;
            let data_loss =
                DataShape::from(&prev_ddl).lost_in(&(&renamed).into(), &(&cur_ddl).into());
            (diff.sql_statements, diff.warnings, data_loss)
        }
        _ => return Err(MigrationError::DialectMismatch),
    };

    // Link the produced snapshot into the chain: it succeeds `prev`. A fresh
    // empty baseline (no entities, still pointing at the origin) keeps the
    // origin marker instead of adopting the baseline's throwaway id.
    let mut snapshot = current.clone();
    // Kept constraint names are what the database has; record them, as
    // drizzle-kit does, so later migrations address them correctly.
    if let Snapshot::Postgres(snapshot) = &mut snapshot {
        record_preserved_names(snapshot, &preserved_names);
    }
    let prev_is_origin_baseline =
        prev.is_empty() && matches!(prev.prev_ids(), [only] if only == ORIGIN_UUID);
    if prev_is_origin_baseline {
        snapshot.set_prev_ids(vec![ORIGIN_UUID.to_string()]);
    } else {
        snapshot.set_prev_ids(vec![prev.id().to_string()]);
    }

    Ok(Plan {
        statements,
        warnings,
        snapshot,
        data_loss,
        kit,
    })
}

/// Renames, in `snapshot`, each entity in `preserved` from its derived name
/// to the name it keeps.
fn record_preserved_names(
    snapshot: &mut crate::postgres::PostgresSnapshot,
    preserved: &[crate::postgres::diff::PreservedName],
) {
    use crate::postgres::diff::PreservedKind;
    use drizzle_types::postgres::ddl::PostgresEntity;

    for kept in preserved {
        let matches = |schema: &str, table: &str, name: &str| {
            schema == kept.schema && table == kept.table && name == kept.derived
        };
        for entity in &mut snapshot.ddl {
            let name = match (kept.kind, entity) {
                (PreservedKind::Unique, PostgresEntity::UniqueConstraint(u))
                    if matches(&u.schema, &u.table, &u.name) =>
                {
                    &mut u.name
                }
                (PreservedKind::Check, PostgresEntity::CheckConstraint(c))
                    if matches(&c.schema, &c.table, &c.name) =>
                {
                    &mut c.name
                }
                (PreservedKind::Index, PostgresEntity::Index(i))
                    if matches(&i.schema, &i.table, &i.name) =>
                {
                    &mut i.name
                }
                (PreservedKind::PrimaryKey, PostgresEntity::PrimaryKey(p))
                    if matches(&p.schema, &p.table, &p.name) =>
                {
                    &mut p.name
                }
                (PreservedKind::ForeignKey, PostgresEntity::ForeignKey(f))
                    if matches(&f.schema, &f.table, &f.name) =>
                {
                    &mut f.name
                }
                _ => continue,
            };
            *name = kept.kept.clone().into();
        }
    }
}

/// Diffs two [`Schema`] values (for example two `#[derive(SQLiteSchema)]` structs).
///
/// Same as [`diff`] on their [`Schema::to_snapshot`] results.
///
/// # Errors
///
/// The same as for [`diff`].
pub fn diff_schemas<From: Schema, To: Schema>(
    prev: &From,
    current: &To,
) -> Result<Plan, MigrationError> {
    let prev = prev.to_snapshot();
    let current = current.to_snapshot();
    diff(&prev, &current)
}

/// Diffs two [`Schema`] values using `options`.
///
/// Same as [`diff_with`] on their [`Schema::to_snapshot`] results.
///
/// # Examples
///
/// ```rust,no_run
/// use drizzle_migrations::{DiffOptions, Schema, Snapshot, diff_schemas_with};
/// use drizzle_types::Dialect;
///
/// # #[derive(Default)]
/// # struct FromSchema;
/// # #[derive(Default)]
/// # struct ToSchema;
/// # impl Schema for FromSchema {
/// #     fn to_snapshot(&self) -> Snapshot { Snapshot::empty(Dialect::SQLite) }
/// #     fn dialect(&self) -> Dialect { Dialect::SQLite }
/// # }
/// # impl Schema for ToSchema {
/// #     fn to_snapshot(&self) -> Snapshot { Snapshot::empty(Dialect::SQLite) }
/// #     fn dialect(&self) -> Dialect { Dialect::SQLite }
/// # }
/// let migration = diff_schemas_with(
///     &FromSchema,
///     &ToSchema,
///     &DiffOptions::new().rename_column("users", "displayName", "display_name"),
/// )?;
/// # let _ = migration;
/// # Ok::<(), drizzle_migrations::MigrationError>(())
/// ```
///
/// # Errors
///
/// The same as for [`diff_with`].
pub fn diff_schemas_with<From: Schema, To: Schema>(
    prev: &From,
    current: &To,
    options: &DiffOptions,
) -> Result<Plan, MigrationError> {
    let prev = prev.to_snapshot();
    let current = current.to_snapshot();
    diff_with(&prev, &current, options)
}

/// Maps [`DiffOptions`] onto the MySQL differ's options.
pub(crate) fn mysql_diff_options(
    options: &DiffOptions,
) -> Result<crate::mysql::diff::DiffOptions, MigrationError> {
    if options.strict_renames
        && (!options.renames.enum_renames.is_empty()
            || !options.renames.index_renames.is_empty()
            || !options.renames.constraint_renames.is_empty())
    {
        return Err(MigrationError::ConfigError(
            "mysql rename_enum, rename_index and rename_constraint hints are not supported"
                .to_string(),
        ));
    }
    Ok(crate::mysql::diff::DiffOptions {
        strict_renames: options.strict_renames,
        catalog_defaults: options.mysql_catalog_defaults.clone(),
        renames: crate::mysql::diff::RenameHints {
            tables: options
                .renames
                .table_renames
                .iter()
                .map(|hint| crate::mysql::diff::TableRename {
                    database: hint.schema.clone(),
                    from: hint.from.clone(),
                    to: hint.to.clone(),
                })
                .collect(),
            columns: options
                .renames
                .column_renames
                .iter()
                .map(|hint| crate::mysql::diff::ColumnRename {
                    database: hint.schema.clone(),
                    table: hint.table.clone(),
                    from: hint.from.clone(),
                    to: hint.to.clone(),
                })
                .collect(),
            views: options
                .renames
                .view_renames
                .iter()
                .map(|hint| crate::mysql::diff::ViewRename {
                    database: hint.schema.clone(),
                    from: hint.from.clone(),
                    to: hint.to.clone(),
                })
                .collect(),
        },
    })
}

pub(crate) fn apply_sqlite_rename_hints(
    prev: &mut SQLiteDDL,
    cur: &SQLiteDDL,
    options: &DiffOptions,
) -> Result<Vec<String>, MigrationError> {
    let mut statements = Vec::new();

    if !options.renames.schema_renames.is_empty() && options.strict_renames {
        return Err(MigrationError::ConfigError(
            "sqlite rename_schema hint is not supported".to_string(),
        ));
    }

    if options.strict_renames
        && (!options.renames.enum_renames.is_empty()
            || !options.renames.index_renames.is_empty()
            || !options.renames.constraint_renames.is_empty())
    {
        return Err(MigrationError::ConfigError(
            "sqlite rename_enum, rename_index and rename_constraint hints are not supported"
                .to_string(),
        ));
    }

    for hint in &options.renames.table_renames {
        if hint.schema.is_some() {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(
                    "sqlite rename_table hint does not support schema".to_string(),
                ));
            }
            continue;
        }

        if !valid_rename_name(&hint.from) || !valid_rename_name(&hint.to) || hint.from == hint.to {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "invalid sqlite table rename hint: {} -> {}",
                    hint.from, hint.to
                )));
            }
            continue;
        }

        let can_apply = prev.tables.one(&hint.from).is_some()
            && cur.tables.one(&hint.to).is_some()
            && prev.tables.one(&hint.to).is_none();

        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "sqlite table rename hint did not match snapshots: {} -> {}",
                    hint.from, hint.to
                )));
            }
            continue;
        }

        statements.push(format!(
            "ALTER TABLE `{}` RENAME TO `{}`;",
            hint.from.replace('`', "``"),
            hint.to.replace('`', "``")
        ));
        crate::sqlite::diff::apply_table_rename(prev, &hint.from, &hint.to);
    }

    for hint in &options.renames.column_renames {
        if hint.schema.is_some() {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(
                    "sqlite rename_column hint does not support schema".to_string(),
                ));
            }
            continue;
        }

        if !valid_rename_name(&hint.table)
            || !valid_rename_name(&hint.from)
            || !valid_rename_name(&hint.to)
            || hint.from == hint.to
        {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "invalid sqlite column rename hint: {}.{} -> {}",
                    hint.table, hint.from, hint.to
                )));
            }
            continue;
        }

        let can_apply = prev.columns.one(&hint.table, &hint.from).is_some()
            && cur.columns.one(&hint.table, &hint.to).is_some()
            && prev.columns.one(&hint.table, &hint.to).is_none();

        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "sqlite column rename hint did not match snapshots: {}.{} -> {}",
                    hint.table, hint.from, hint.to
                )));
            }
            continue;
        }

        statements.push(format!(
            "ALTER TABLE `{}` RENAME COLUMN `{}` TO `{}`;",
            hint.table.replace('`', "``"),
            hint.from.replace('`', "``"),
            hint.to.replace('`', "``")
        ));
        crate::sqlite::diff::apply_column_rename(prev, &hint.table, &hint.from, &hint.to);
    }

    for hint in &options.renames.view_renames {
        if hint.schema.is_some() {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(
                    "sqlite rename_view hint does not support schema".to_string(),
                ));
            }
            continue;
        }
        let current = cur.views.one(&hint.to).cloned();
        let can_apply = valid_rename_name(&hint.from)
            && valid_rename_name(&hint.to)
            && hint.from != hint.to
            && prev.views.one(&hint.from).is_some()
            && current.is_some()
            && prev.views.one(&hint.to).is_none();
        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "sqlite view rename hint did not match snapshots: {} -> {}",
                    hint.from, hint.to
                )));
            }
            continue;
        }

        let current = current.expect("validated current SQLite view");
        statements.push(format!("DROP VIEW `{}`;", hint.from.replace('`', "``")));
        statements.push(current.create_view_sql());
        if let Some(previous) = prev
            .views
            .list_mut()
            .iter_mut()
            .find(|view| view.name.as_ref() == hint.from)
        {
            *previous = current;
        }
    }

    Ok(statements)
}

/// The renames of a `PostgreSQL` diff's hints: their SQL, and for
/// drizzle-kit's format 10 snapshot their rename deltas and footprints.
#[derive(Default)]
pub(crate) struct PostgresRenames {
    pub(crate) statements: Vec<String>,
    pub(crate) deltas: Vec<serde_json::Value>,
    pub(crate) footprints: Vec<Footprint>,
    /// The hints that apply to the two snapshots.
    applied: RenameHints,
}

impl PostgresRenames {
    fn push(
        &mut self,
        sql: String,
        statement: &KitStatement<'_>,
        entity_type: &str,
        identity: &[&str],
        to: &str,
    ) {
        let sqls = [sql];
        self.footprints.push(statement.footprint(&sqls));
        let [sql] = sqls;
        self.statements.push(sql);
        let set = serde_json::Map::from_iter([("name".to_string(), to.into())]);
        self.deltas.push(rename_delta(entity_type, identity, set));
    }
}

pub(crate) fn apply_postgres_rename_hints(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    options: &DiffOptions,
) -> Result<PostgresRenames, MigrationError> {
    let mut renames = PostgresRenames::default();

    for hint in &options.renames.schema_renames {
        if !valid_rename_name(&hint.from) || !valid_rename_name(&hint.to) || hint.from == hint.to {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "invalid postgres schema rename hint: {} -> {}",
                    hint.from, hint.to
                )));
            }
            continue;
        }

        let can_apply = prev.schemas.one(&hint.from).is_some()
            && cur.schemas.one(&hint.to).is_some()
            && prev.schemas.one(&hint.to).is_none();

        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "postgres schema rename hint did not match snapshots: {} -> {}",
                    hint.from, hint.to
                )));
            }
            continue;
        }

        renames.applied.schema_renames.push(hint.clone());
        renames.push(
            format!("ALTER SCHEMA \"{}\" RENAME TO \"{}\";", hint.from, hint.to),
            &KitStatement::RenameSchema {
                from: &hint.from,
                to: &hint.to,
            },
            "schemas",
            &[&hint.from],
            &hint.to,
        );
        crate::postgres::diff::apply_schema_rename(prev, &hint.from, &hint.to);
    }

    for hint in &options.renames.enum_renames {
        let schema = hint.schema.as_deref().unwrap_or("public");
        let can_apply = valid_rename_name(schema)
            && valid_rename_name(&hint.from)
            && valid_rename_name(&hint.to)
            && hint.from != hint.to
            && prev.enums.one(schema, &hint.from).is_some()
            && cur.enums.one(schema, &hint.to).is_some()
            && prev.enums.one(schema, &hint.to).is_none();
        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "postgres enum rename hint did not match snapshots: {}.{} -> {}",
                    schema, hint.from, hint.to
                )));
            }
            continue;
        }

        renames.applied.enum_renames.push(hint.clone());
        renames.push(
            format!(
                "ALTER TYPE {} RENAME TO {};",
                pg_qualified(schema, &hint.from),
                pg_ident(&hint.to)
            ),
            &KitStatement::RenameEnum {
                schema,
                from: &hint.from,
                to: &hint.to,
            },
            "enums",
            &[schema, &hint.from],
            &hint.to,
        );
        apply_postgres_enum_rename(prev, schema, &hint.from, &hint.to);
    }

    // Tables and views share their names. A view that hands its own to a table
    // goes first.
    let is_name_reused = |view: &ViewRenameHint| {
        let mut tables = options.renames.table_renames.iter();
        tables.any(|table| {
            let schema_of = |schema: &'_ Option<String>| schema.clone().unwrap_or("public".into());
            table.to == view.from && schema_of(&table.schema) == schema_of(&view.schema)
        })
    };
    apply_view_renames(prev, cur, options, &mut renames, is_name_reused)?;
    for hint in &options.renames.table_renames {
        let schema = hint.schema.as_deref().unwrap_or("public");
        if !valid_rename_name(schema)
            || !valid_rename_name(&hint.from)
            || !valid_rename_name(&hint.to)
            || hint.from == hint.to
        {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "invalid postgres table rename hint: {}.{} -> {}",
                    schema, hint.from, hint.to
                )));
            }
            continue;
        }

        let can_apply = prev.tables.one(schema, &hint.from).is_some()
            && cur.tables.one(schema, &hint.to).is_some()
            && prev.tables.one(schema, &hint.to).is_none();

        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "postgres table rename hint did not match snapshots: {}.{} -> {}",
                    schema, hint.from, hint.to
                )));
            }
            continue;
        }

        renames.applied.table_renames.push(hint.clone());
        renames.push(
            format!(
                "ALTER TABLE {} RENAME TO {};",
                pg_qualified(schema, &hint.from),
                pg_ident(&hint.to)
            ),
            &KitStatement::RenameTable {
                schema,
                from: &hint.from,
                to: &hint.to,
            },
            "tables",
            &[schema, &hint.from],
            &hint.to,
        );
        crate::postgres::diff::apply_table_rename(prev, schema, &hint.from, &hint.to);
    }

    for hint in &options.renames.column_renames {
        let schema = hint.schema.as_deref().unwrap_or("public");
        if !valid_rename_name(schema)
            || !valid_rename_name(&hint.table)
            || !valid_rename_name(&hint.from)
            || !valid_rename_name(&hint.to)
            || hint.from == hint.to
        {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "invalid postgres column rename hint: {}.{}.{} -> {}",
                    schema, hint.table, hint.from, hint.to
                )));
            }
            continue;
        }

        let can_apply = prev.columns.one(schema, &hint.table, &hint.from).is_some()
            && cur.columns.one(schema, &hint.table, &hint.to).is_some()
            && prev.columns.one(schema, &hint.table, &hint.to).is_none();

        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "postgres column rename hint did not match snapshots: {}.{}.{} -> {}",
                    schema, hint.table, hint.from, hint.to
                )));
            }
            continue;
        }

        renames.applied.column_renames.push(hint.clone());
        renames.push(
            format!(
                "ALTER TABLE {} RENAME COLUMN {} TO {};",
                pg_qualified(schema, &hint.table),
                pg_ident(&hint.from),
                pg_ident(&hint.to)
            ),
            &KitStatement::RenameColumn {
                schema,
                table: &hint.table,
                from: &hint.from,
                to: &hint.to,
            },
            "columns",
            &[schema, &hint.table, &hint.from],
            &hint.to,
        );
        crate::postgres::diff::apply_column_rename(prev, schema, &hint.table, &hint.from, &hint.to);
    }

    for hint in &options.renames.constraint_renames {
        if !apply_constraint_rename(prev, cur, hint, &mut renames) && options.strict_renames {
            return Err(MigrationError::ConfigError(format!(
                "postgres {:?} rename hint did not match snapshots: {}.{}.{} -> {}",
                hint.kind,
                hint.schema.as_deref().unwrap_or("public"),
                hint.table,
                hint.from,
                hint.to
            )));
        }
    }
    for hint in &options.renames.index_renames {
        if !apply_index_rename(prev, cur, hint, &mut renames) && options.strict_renames {
            return Err(MigrationError::ConfigError(format!(
                "postgres index rename hint did not match snapshots: {}.{}.{} -> {}",
                hint.schema.as_deref().unwrap_or("public"),
                hint.table,
                hint.from,
                hint.to
            )));
        }
    }
    let (constraints, indexes) = moved_names(prev, cur);
    for hint in &constraints {
        apply_constraint_rename(prev, cur, hint, &mut renames);
    }
    for hint in &indexes {
        apply_index_rename(prev, cur, hint, &mut renames);
    }

    apply_view_renames(prev, cur, options, &mut renames, |hint| {
        !is_name_reused(hint)
    })?;

    Ok(renames)
}

/// Renames the views of the hints for which `is_meant` holds.
fn apply_view_renames(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    options: &DiffOptions,
    renames: &mut PostgresRenames,
    is_meant: impl Fn(&ViewRenameHint) -> bool,
) -> Result<(), MigrationError> {
    let hints = options.renames.view_renames.iter();
    for hint in hints.filter(|hint| is_meant(hint)) {
        let schema = hint.schema.as_deref().unwrap_or("public");
        let current = cur.views.one(schema, &hint.to);
        let previous = prev.views.one(schema, &hint.from);
        let can_apply = valid_rename_name(schema)
            && valid_rename_name(&hint.from)
            && valid_rename_name(&hint.to)
            && hint.from != hint.to
            && previous.is_some()
            && current.is_some()
            && prev.views.one(schema, &hint.to).is_none();
        if !can_apply {
            if options.strict_renames {
                return Err(MigrationError::ConfigError(format!(
                    "postgres view rename hint did not match snapshots: {}.{} -> {}",
                    schema, hint.from, hint.to
                )));
            }
            continue;
        }

        let kind = if previous.is_some_and(|view| view.materialized) {
            "MATERIALIZED VIEW"
        } else {
            "VIEW"
        };
        renames.applied.view_renames.push(hint.clone());
        renames.push(
            format!(
                "ALTER {kind} {} RENAME TO {};",
                pg_qualified(schema, &hint.from),
                pg_ident(&hint.to)
            ),
            &KitStatement::RenameView {
                schema,
                from: &hint.from,
                to: &hint.to,
            },
            "views",
            &[schema, &hint.from],
            &hint.to,
        );
        rename_postgres_view(prev, schema, &hint.from, &hint.to);
    }
    Ok(())
}

/// Renames a view, also for its indexes.
fn rename_postgres_view(ddl: &mut PostgresDDL, schema: &str, from: &str, to: &str) {
    for view in ddl.views.list_mut() {
        if view.schema == schema && view.name == from {
            view.name = to.to_string().into();
        }
    }
    for index in ddl.indexes.list_mut() {
        if index.schema == schema && index.table == from {
            index.table = to.to_string().into();
        }
    }
}

/// Renames the constraint of `hint` in `prev`, or returns `false` when the hint
/// does not fit.
fn apply_constraint_rename(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    hint: &ConstraintRenameHint,
    renames: &mut PostgresRenames,
) -> bool {
    let schema = hint.schema.as_deref().unwrap_or("public");
    let (table, from, to) = (hint.table.as_str(), hint.from.as_str(), hint.to.as_str());
    let can_apply = valid_rename_name(schema)
        && valid_rename_name(table)
        && valid_rename_name(from)
        && valid_rename_name(to)
        && from != to
        && postgres_constraint_exists(prev, hint.kind, schema, table, from)
        && !postgres_constraint_exists(prev, hint.kind, schema, table, to)
        && postgres_constraint_exists(cur, hint.kind, schema, table, to);
    if !can_apply {
        return false;
    }

    let (kind, entity_type, columns) =
        postgres_constraint_columns(prev, hint.kind, schema, table, from);
    renames.applied.constraint_renames.push(hint.clone());
    renames.push(
        format!(
            "ALTER TABLE {} RENAME CONSTRAINT {} TO {};",
            pg_qualified(schema, table),
            pg_ident(from),
            pg_ident(to)
        ),
        &KitStatement::RenameConstraint {
            schema,
            table,
            from,
            to,
            kind,
            columns,
        },
        entity_type,
        &[schema, table, from],
        to,
    );
    rename_postgres_constraint(prev, hint.kind, schema, table, from, to);
    true
}

/// Renames the index of `hint` in `prev`, or returns `false` when the hint does
/// not fit.
fn apply_index_rename(
    prev: &mut PostgresDDL,
    cur: &PostgresDDL,
    hint: &IndexRenameHint,
    renames: &mut PostgresRenames,
) -> bool {
    let schema = hint.schema.as_deref().unwrap_or("public");
    let can_apply = valid_rename_name(schema)
        && valid_rename_name(&hint.table)
        && valid_rename_name(&hint.from)
        && valid_rename_name(&hint.to)
        && hint.from != hint.to
        && cur
            .indexes
            .one(schema, &hint.to)
            .is_some_and(|index| index.table == hint.table)
        && prev.indexes.one(schema, &hint.to).is_none();
    let mut indexes = prev.indexes.list_mut().iter_mut();
    let index = indexes.find(|index| {
        index.schema == schema && index.name == hint.from && index.table == hint.table
    });
    let Some(index) = index.filter(|_| can_apply) else {
        return false;
    };

    let columns = index.columns.iter().filter(|column| !column.is_expression);
    renames.applied.index_renames.push(hint.clone());
    renames.push(
        format!(
            "ALTER INDEX {} RENAME TO {};",
            pg_qualified(schema, &hint.from),
            pg_ident(&hint.to)
        ),
        &KitStatement::RenameIndex {
            schema,
            table: &hint.table,
            from: &hint.from,
            to: &hint.to,
            columns: columns.map(|column| column.value.as_ref()).collect(),
        },
        "indexes",
        &[schema, &hint.from],
        &hint.to,
    );
    index.name = Cow::Owned(hint.to.clone());
    true
}

/// The renames of keys, uniques and indexes whose name in `prev` goes to
/// another table in `cur`, which shares them with the whole schema.
///
/// This is what a table rename leads to when the old name is used again: the
/// key of `people`, now `persons`, is still `people_pkey`, which the new `people`
/// needs.
fn moved_names(
    prev: &PostgresDDL,
    cur: &PostgresDDL,
) -> (Vec<ConstraintRenameHint>, Vec<IndexRenameHint>) {
    use crate::postgres::collection::{indexes_equivalent, uniques_equivalent};

    /// The schema, table and name of each of `prev` whose name another table
    /// has in `cur`, and the name of its counterpart there.
    fn moved<'a, T>(
        prev: &'a [T],
        cur: &'a [T],
        place: impl Fn(&T) -> (&str, &str, &str),
        is_counterpart: impl Fn(&T, &T) -> bool,
    ) -> Vec<(&'a str, &'a str, &'a str, &'a str)> {
        let tables: HashMap<_, _> = cur
            .iter()
            .map(|new| {
                let (schema, table, name) = place(new);
                ((schema, name), table)
            })
            .collect();
        let is_moved = |old: &&T| {
            let (schema, table, name) = place(old);
            let taken_by = tables.get(&(schema, name));
            taken_by.is_some_and(|taken_by| *taken_by != table)
        };
        let mut moved = prev.iter().filter(is_moved).peekable();
        if moved.peek().is_none() {
            return Vec::new();
        }
        let names: HashSet<_> = prev
            .iter()
            .map(|old| {
                let (schema, _, name) = place(old);
                (schema, name)
            })
            .collect();
        moved
            .filter_map(|old| {
                let (schema, table, from) = place(old);
                cur.iter().find_map(|new| {
                    let (new_schema, new_table, to) = place(new);
                    ((new_schema, new_table) == (schema, table)
                        && !names.contains(&(schema, to))
                        && is_counterpart(old, new))
                    .then_some((schema, table, from, to))
                })
            })
            .collect()
    }

    let pks = moved(
        prev.pks.list(),
        cur.pks.list(),
        |pk| (&pk.schema, &pk.table, &pk.name),
        // A table has one.
        |_, _| true,
    );
    let uniques = moved(
        prev.uniques.list(),
        cur.uniques.list(),
        |unique| (&unique.schema, &unique.table, &unique.name),
        |old, new| {
            let mut old = old.clone();
            old.name.clone_from(&new.name);
            uniques_equivalent(&old, new)
        },
    );
    let indexes = moved(
        prev.indexes.list(),
        cur.indexes.list(),
        |index| (&index.schema, &index.table, &index.name),
        |old, new| {
            let mut old = old.clone();
            old.name.clone_from(&new.name);
            indexes_equivalent(&old, new)
        },
    );

    let pks = pks.into_iter().map(|key| (ConstraintKind::PrimaryKey, key));
    let uniques = uniques.into_iter().map(|key| (ConstraintKind::Unique, key));
    let constraints = pks.chain(uniques);
    let constraints = constraints.map(|(kind, (schema, table, from, to))| ConstraintRenameHint {
        kind,
        schema: Some(schema.to_string()),
        table: table.to_string(),
        from: from.to_string(),
        to: to.to_string(),
    });
    let indexes = indexes.into_iter();
    let indexes = indexes.map(|(schema, table, from, to)| IndexRenameHint {
        schema: Some(schema.to_string()),
        table: table.to_string(),
        from: from.to_string(),
        to: to.to_string(),
    });
    (constraints.collect(), indexes.collect())
}

/// `current` with the names that its entities have in `prev`, which the rename
/// hints that apply to the two lead from, and those hints.
pub(crate) fn undo_postgres_renames(
    prev: &PostgresDDL,
    mut current: PostgresDDL,
    renames: &RenameHints,
) -> (PostgresDDL, RenameHints) {
    let options = DiffOptions::new().with_renames(renames.clone());
    let applied = apply_postgres_rename_hints(&mut prev.clone(), &current, &options)
        .expect("only strict hints fail")
        .applied;
    let public = |schema: &Option<String>| schema.clone().unwrap_or_else(|| "public".to_string());

    // The last rename is undone first, while its hint's other names are current.
    // What has the old name in `current` is new, so `prev` has nothing like it.
    for hint in applied.view_renames.iter().rev() {
        let schema = public(&hint.schema);
        let views = current.views.list_mut();
        views.retain(|view| view.schema != schema || view.name != hint.from);
        rename_postgres_view(&mut current, &schema, &hint.to, &hint.from);
    }
    for hint in applied.index_renames.iter().rev() {
        let schema = public(&hint.schema);
        for index in current.indexes.list_mut() {
            if index.schema == schema && index.name == hint.to {
                index.name = hint.from.clone().into();
            }
        }
    }
    for hint in applied.constraint_renames.iter().rev() {
        let schema = public(&hint.schema);
        let (from, to) = (&hint.from, &hint.to);
        rename_postgres_constraint(&mut current, hint.kind, &schema, &hint.table, to, from);
    }
    for hint in applied.column_renames.iter().rev() {
        let schema = public(&hint.schema);
        let (from, to) = (&hint.from, &hint.to);
        current.columns.list_mut().retain(|column| {
            column.schema != schema || column.table != hint.table || column.name != *from
        });
        crate::postgres::diff::apply_column_rename(&mut current, &schema, &hint.table, to, from);
    }
    for hint in applied.table_renames.iter().rev() {
        let schema = public(&hint.schema);
        current.remove_table(&schema, &hint.from);
        crate::postgres::diff::apply_table_rename(&mut current, &schema, &hint.to, &hint.from);
    }
    for hint in applied.enum_renames.iter().rev() {
        let schema = public(&hint.schema);
        let enums = current.enums.list_mut();
        enums.retain(|e| e.schema != schema || e.name != hint.from);
        apply_postgres_enum_rename(&mut current, &schema, &hint.to, &hint.from);
    }
    for hint in applied.schema_renames.iter().rev() {
        current.remove_schema(&hint.from);
        crate::postgres::diff::apply_schema_rename(&mut current, &hint.to, &hint.from);
    }
    (current, applied)
}

/// drizzle-kit's kind, entity type and columns of the constraint `name` of
/// `kind` on `schema.table`, for the footprint of its rename.
fn postgres_constraint_columns(
    ddl: &PostgresDDL,
    kind: ConstraintKind,
    schema: &str,
    table: &str,
    name: &str,
) -> (KitConstraintKind, &'static str, Vec<String>) {
    let here = |s: &str, t: &str, n: &str| s == schema && t == table && n == name;
    let names = |columns: &[Cow<'static, str>]| columns.iter().map(ToString::to_string).collect();
    match kind {
        ConstraintKind::Unique => (
            KitConstraintKind::Unique,
            "uniques",
            ddl.uniques
                .list()
                .iter()
                .find(|c| here(&c.schema, &c.table, &c.name))
                .map(|c| names(&c.columns))
                .unwrap_or_default(),
        ),
        ConstraintKind::PrimaryKey => (
            KitConstraintKind::PrimaryKey,
            "pks",
            ddl.pks
                .list()
                .iter()
                .find(|c| here(&c.schema, &c.table, &c.name))
                .map(|c| names(&c.columns))
                .unwrap_or_default(),
        ),
        ConstraintKind::ForeignKey => (
            KitConstraintKind::ForeignKey,
            "fks",
            ddl.fks
                .list()
                .iter()
                .find(|c| here(&c.schema, &c.table, &c.name))
                .map(|c| names(&c.columns))
                .unwrap_or_default(),
        ),
        ConstraintKind::Check => (
            KitConstraintKind::Check,
            "checks",
            ddl.checks
                .list()
                .iter()
                .find(|c| here(&c.schema, &c.table, &c.name))
                .map(|c| {
                    check_columns(
                        &c.value,
                        ddl.columns
                            .for_table(schema, table)
                            .into_iter()
                            .map(|column| column.name.as_ref()),
                    )
                })
                .unwrap_or_default(),
        ),
    }
}

fn valid_rename_name(name: &str) -> bool {
    !name.trim().is_empty()
}

/// Quotes a PostgreSQL identifier.
fn pg_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether `ddl` has a constraint of `kind` named `name` on `schema.table`.
fn postgres_constraint_exists(
    ddl: &PostgresDDL,
    kind: ConstraintKind,
    schema: &str,
    table: &str,
    name: &str,
) -> bool {
    let here = |s: &str, t: &str, n: &str| s == schema && t == table && n == name;
    match kind {
        ConstraintKind::Unique => ddl
            .uniques
            .list()
            .iter()
            .any(|c| here(&c.schema, &c.table, &c.name)),
        ConstraintKind::Check => ddl
            .checks
            .list()
            .iter()
            .any(|c| here(&c.schema, &c.table, &c.name)),
        ConstraintKind::PrimaryKey => ddl
            .pks
            .list()
            .iter()
            .any(|c| here(&c.schema, &c.table, &c.name)),
        ConstraintKind::ForeignKey => ddl
            .fks
            .list()
            .iter()
            .any(|c| here(&c.schema, &c.table, &c.name)),
    }
}

/// Renames constraint `from` of `kind` on `schema.table` to `to` in `ddl`.
fn rename_postgres_constraint(
    ddl: &mut PostgresDDL,
    kind: ConstraintKind,
    schema: &str,
    table: &str,
    from: &str,
    to: &str,
) {
    let here = |s: &str, t: &str, n: &str| s == schema && t == table && n == from;
    let renamed = || Cow::Owned(to.to_string());
    match kind {
        ConstraintKind::Unique => {
            for c in ddl.uniques.list_mut() {
                if here(&c.schema, &c.table, &c.name) {
                    c.name = renamed();
                }
            }
        }
        ConstraintKind::Check => {
            for c in ddl.checks.list_mut() {
                if here(&c.schema, &c.table, &c.name) {
                    c.name = renamed();
                }
            }
        }
        ConstraintKind::PrimaryKey => {
            for c in ddl.pks.list_mut() {
                if here(&c.schema, &c.table, &c.name) {
                    c.name = renamed();
                }
            }
        }
        ConstraintKind::ForeignKey => {
            for c in ddl.fks.list_mut() {
                if here(&c.schema, &c.table, &c.name) {
                    c.name = renamed();
                }
            }
        }
    }
}

/// `"schema"."name"`, or just `"name"` in `public`, as drizzle-kit writes it.
fn pg_qualified(schema: &str, name: &str) -> String {
    if schema == "public" {
        pg_ident(name)
    } else {
        format!("{}.{}", pg_ident(schema), pg_ident(name))
    }
}

/// Renames enum `schema.from` to `to` in `ddl`, along with the columns that
/// use it.
fn apply_postgres_enum_rename(ddl: &mut PostgresDDL, schema: &str, from: &str, to: &str) {
    for enum_ in ddl.enums.list_mut() {
        if enum_.schema.as_ref() == schema && enum_.name.as_ref() == from {
            enum_.name = Cow::Owned(to.to_string());
        }
    }
    for column in ddl.columns.list_mut() {
        if column.sql_type.as_ref() == from
            && column.type_schema.as_deref().unwrap_or("public") == schema
        {
            column.sql_type = Cow::Owned(to.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mysql::{MySQLEntity, MySQLSnapshot, View as MySQLView};
    use crate::postgres::PostgresSnapshot;
    use crate::postgres::ddl::{
        Column as PgColumn, PostgresEntity, Schema as PgSchema, Table as PgTable, View as PgView,
    };
    use crate::schema::Schema as MigrationSchema;
    use crate::sqlite::SQLiteSnapshot;
    use crate::sqlite::ddl::{Column, SQLiteEntity, Table, View as SQLiteView};

    #[derive(Default)]
    struct EmptySQLiteSchema;

    impl MigrationSchema for EmptySQLiteSchema {
        fn dialect(&self) -> drizzle_types::Dialect {
            drizzle_types::Dialect::SQLite
        }

        fn to_snapshot(&self) -> Snapshot {
            Snapshot::empty(drizzle_types::Dialect::SQLite)
        }
    }

    #[test]
    fn test_generate_empty_to_empty_for_every_dialect() {
        for dialect in [
            drizzle_types::Dialect::SQLite,
            drizzle_types::Dialect::PostgreSQL,
            drizzle_types::Dialect::MySQL,
        ] {
            let prev = Snapshot::empty(dialect);
            let cur = Snapshot::empty(dialect);
            let migration = diff(&prev, &cur).unwrap();
            assert!(
                migration.statements.is_empty(),
                "{dialect:?} empty snapshots must have no diff"
            );
        }
    }

    #[test]
    fn shared_view_rename_hint_uses_each_dialects_supported_operation() {
        let mut sqlite_previous = SQLiteSnapshot::new();
        let mut sqlite_old = SQLiteView::new("old_view");
        sqlite_old.definition = Some(Cow::Borrowed("SELECT 1"));
        sqlite_previous.add_entity(SQLiteEntity::View(sqlite_old));
        let mut sqlite_current = SQLiteSnapshot::new();
        let mut sqlite_new = SQLiteView::new("new_view");
        sqlite_new.definition = Some(Cow::Borrowed("SELECT 1"));
        sqlite_current.add_entity(SQLiteEntity::View(sqlite_new));

        let mut postgres_previous = PostgresSnapshot::new();
        let mut postgres_old = PgView::new("public", "old_view");
        postgres_old.definition = Some(Cow::Borrowed("SELECT 1"));
        postgres_previous.add_entity(PostgresEntity::View(postgres_old));
        let mut postgres_current = PostgresSnapshot::new();
        let mut postgres_new = PgView::new("public", "new_view");
        postgres_new.definition = Some(Cow::Borrowed("SELECT 1"));
        postgres_current.add_entity(PostgresEntity::View(postgres_new));

        let mut mysql_previous = MySQLSnapshot::new();
        mysql_previous.add_entity(MySQLEntity::View(MySQLView::new("old_view", "SELECT 1")));
        let mut mysql_current = MySQLSnapshot::new();
        mysql_current.add_entity(MySQLEntity::View(MySQLView::new("new_view", "SELECT 1")));

        let cases = [
            (
                Snapshot::SQLite(sqlite_previous),
                Snapshot::SQLite(sqlite_current),
                vec![
                    "DROP VIEW `old_view`;".to_string(),
                    "CREATE VIEW `new_view` AS SELECT 1;".to_string(),
                ],
            ),
            (
                Snapshot::Postgres(postgres_previous),
                Snapshot::Postgres(postgres_current),
                vec!["ALTER VIEW \"old_view\" RENAME TO \"new_view\";".to_string()],
            ),
            (
                Snapshot::MySQL(mysql_previous),
                Snapshot::MySQL(mysql_current),
                vec!["RENAME TABLE `old_view` TO `new_view`;".to_string()],
            ),
        ];

        for (previous, current, expected) in cases {
            let plan = diff_with(
                &previous,
                &current,
                &DiffOptions::new()
                    .rename_view("old_view", "new_view")
                    .strict_renames(true),
            )
            .expect("view rename hint");
            assert_eq!(plan.statements, expected, "{:?}", previous.dialect());
        }
    }

    #[test]
    fn test_generate_create_table() {
        let prev = Snapshot::empty(drizzle_types::Dialect::SQLite);

        let mut cur_snap = SQLiteSnapshot::new();
        cur_snap.add_entity(SQLiteEntity::Table(Table::new("users")));
        cur_snap.add_entity(SQLiteEntity::Column(
            Column::new("users", "id", "integer").not_null(),
        ));
        cur_snap.add_entity(SQLiteEntity::Column(
            Column::new("users", "name", "text").not_null(),
        ));
        let cur = Snapshot::SQLite(cur_snap);

        let migration = diff(&prev, &cur).unwrap();
        assert!(!migration.statements.is_empty());
        assert!(migration.statements[0].contains("CREATE TABLE"));
        assert!(migration.statements[0].contains("users"));
    }

    #[test]
    fn test_generate_dialect_mismatch() {
        let prev = Snapshot::empty(drizzle_types::Dialect::SQLite);
        let cur = Snapshot::empty(drizzle_types::Dialect::PostgreSQL);
        let result = diff(&prev, &cur);
        assert!(matches!(result, Err(MigrationError::DialectMismatch)));
    }

    #[test]
    fn test_diff_schemas_empty() {
        let prev = EmptySQLiteSchema;
        let cur = EmptySQLiteSchema;
        let migration = diff_schemas(&prev, &cur).unwrap();
        assert!(migration.statements.is_empty());
    }

    #[test]
    fn test_diff_with_sqlite_rename_hints() {
        let mut prev_snap = SQLiteSnapshot::new();
        prev_snap.add_entity(SQLiteEntity::Table(Table::new("users")));
        prev_snap.add_entity(SQLiteEntity::Column(
            Column::new("users", "full_name", "text").not_null(),
        ));

        let mut cur_snap = SQLiteSnapshot::new();
        cur_snap.add_entity(SQLiteEntity::Table(Table::new("accounts")));
        cur_snap.add_entity(SQLiteEntity::Column(
            Column::new("accounts", "display_name", "text").not_null(),
        ));

        let prev = Snapshot::SQLite(prev_snap);
        let cur = Snapshot::SQLite(cur_snap);

        let options = DiffOptions::new()
            .rename_table("users", "accounts")
            .rename_column("accounts", "full_name", "display_name");

        let migration = diff_with(&prev, &cur, &options).unwrap();
        assert_eq!(
            migration.statements,
            vec![
                "ALTER TABLE `users` RENAME TO `accounts`;".to_string(),
                "ALTER TABLE `accounts` RENAME COLUMN `full_name` TO `display_name`;".to_string(),
            ]
        );
    }

    #[test]
    fn test_diff_with_sqlite_table_rename_hint_and_add_column() {
        let mut prev_snap = SQLiteSnapshot::new();
        prev_snap.add_entity(SQLiteEntity::Table(Table::new("users")));
        prev_snap.add_entity(SQLiteEntity::Column(
            Column::new("users", "id", "integer").not_null(),
        ));

        let mut cur_snap = SQLiteSnapshot::new();
        cur_snap.add_entity(SQLiteEntity::Table(Table::new("accounts")));
        cur_snap.add_entity(SQLiteEntity::Column(
            Column::new("accounts", "id", "integer").not_null(),
        ));
        cur_snap.add_entity(SQLiteEntity::Column(Column::new(
            "accounts", "email", "text",
        )));

        let migration = diff_with(
            &Snapshot::SQLite(prev_snap),
            &Snapshot::SQLite(cur_snap),
            &DiffOptions::new().rename_table("users", "accounts"),
        )
        .unwrap();

        assert_eq!(
            migration.statements,
            vec![
                "ALTER TABLE `users` RENAME TO `accounts`;".to_string(),
                "ALTER TABLE `accounts` ADD `email` TEXT;".to_string(),
            ]
        );
    }

    #[test]
    fn test_diff_with_postgres_table_rename_hint_and_add_column() {
        let mut prev_snap = PostgresSnapshot::new();
        prev_snap.add_entity(PostgresEntity::Schema(PgSchema::new("public")));
        prev_snap.add_entity(PostgresEntity::Table(PgTable::new("public", "users")));
        prev_snap.add_entity(PostgresEntity::Column(
            PgColumn::new("public", "users", "id", "integer").not_null(),
        ));

        let mut cur_snap = PostgresSnapshot::new();
        cur_snap.add_entity(PostgresEntity::Schema(PgSchema::new("public")));
        cur_snap.add_entity(PostgresEntity::Table(PgTable::new("public", "accounts")));
        cur_snap.add_entity(PostgresEntity::Column(
            PgColumn::new("public", "accounts", "id", "integer").not_null(),
        ));
        cur_snap.add_entity(PostgresEntity::Column(PgColumn::new(
            "public", "accounts", "email", "text",
        )));

        let migration = diff_with(
            &Snapshot::Postgres(prev_snap),
            &Snapshot::Postgres(cur_snap),
            &DiffOptions::new().rename_table("users", "accounts"),
        )
        .unwrap();

        assert_eq!(
            migration.statements,
            vec![
                "ALTER TABLE \"users\" RENAME TO \"accounts\";".to_string(),
                "ALTER TABLE \"accounts\" ADD COLUMN \"email\" text;".to_string(),
            ]
        );
    }

    /// Tables, each with its primary key's name.
    fn postgres_tables(tables: &[(&'static str, &'static str)]) -> Snapshot {
        let mut snapshot = PostgresSnapshot::new();
        snapshot.add_entity(PostgresEntity::Schema(PgSchema::new("public")));
        for &(table, key) in tables {
            snapshot.add_entity(PostgresEntity::Table(PgTable::new("public", table)));
            snapshot.add_entity(PostgresEntity::Column(
                PgColumn::new("public", table, "id", "integer").not_null(),
            ));
            snapshot.add_entity(PostgresEntity::PrimaryKey(
                crate::postgres::ddl::PrimaryKey::from_strings(
                    "public".to_owned(),
                    table.to_owned(),
                    key.to_owned(),
                    vec!["id".to_owned()],
                ),
            ));
        }
        Snapshot::Postgres(snapshot)
    }

    /// `b` becomes `c`, and `a` takes the name `b`, which also names a key of
    /// the other table.
    #[test]
    fn postgres_renames_in_a_chain_move_the_keys_too() {
        let prev = postgres_tables(&[("a", "a_pkey"), ("b", "b_pkey")]);
        let cur = postgres_tables(&[("b", "b_pkey"), ("c", "c_pkey")]);
        let options = DiffOptions::new()
            .rename_table("b", "c")
            .rename_table("a", "b");
        let migration = diff_with(&prev, &cur, &options).unwrap();
        // A key that does not have to give up its name keeps it.
        assert_eq!(
            migration.statements,
            [
                r#"ALTER TABLE "b" RENAME TO "c";"#,
                r#"ALTER TABLE "a" RENAME TO "b";"#,
                r#"ALTER TABLE "c" RENAME CONSTRAINT "b_pkey" TO "c_pkey";"#,
            ]
        );
    }

    /// The new `a` needs the key name that the old one has.
    #[test]
    fn a_new_table_with_the_old_name_of_a_renamed_one() {
        let prev = postgres_tables(&[("a", "a_pkey")]);
        let cur = postgres_tables(&[("a", "a_pkey"), ("b", "b_pkey")]);
        let options = DiffOptions::new().rename_table("a", "b");
        let migration = diff_with(&prev, &cur, &options).unwrap();
        assert_eq!(
            migration.statements,
            [
                r#"ALTER TABLE "a" RENAME TO "b";"#,
                r#"ALTER TABLE "b" RENAME CONSTRAINT "a_pkey" TO "b_pkey";"#,
                "CREATE TABLE \"a\" (\n\t\"id\" integer NOT NULL,\n\tPRIMARY KEY(\"id\")\n);",
            ]
        );
    }

    #[test]
    fn test_diff_with_strict_rename_hints_errors() {
        let prev = Snapshot::empty(drizzle_types::Dialect::SQLite);
        let cur = Snapshot::empty(drizzle_types::Dialect::SQLite);
        let options = DiffOptions::new()
            .strict_renames(true)
            .rename_table("missing_table", "users");

        let result = diff_with(&prev, &cur, &options);
        assert!(matches!(result, Err(MigrationError::ConfigError(_))));

        let prev = Snapshot::empty(drizzle_types::Dialect::PostgreSQL);
        let cur = Snapshot::empty(drizzle_types::Dialect::PostgreSQL);
        let options = DiffOptions::new()
            .strict_renames(true)
            .rename_schema("missing_schema", "app");

        let result = diff_with(&prev, &cur, &options);
        assert!(matches!(result, Err(MigrationError::ConfigError(_))));
    }
}
