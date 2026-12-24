//! PRAGMAs that report on the schema or maintain the database: functions such
//! as [`table_info`], with a struct for each kind of row.

use core::fmt;

use drizzle_core::error::DrizzleError;

use super::setting::{PragmaStatement, Sealed, TransactionPragma};
use super::{WalCheckpointMode, quote_name};
use crate::prelude::*;
use crate::row::SQLiteRow;

/// A PRAGMA that returns rows decoded into `T`; made by functions such as
/// [`table_info`].
#[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
pub struct Inspect<T> {
    sql: String,
    decode: fn(&SQLiteRow) -> Result<T, DrizzleError>,
}

impl<T> Inspect<T> {
    fn new(sql: impl Into<String>, decode: fn(&SQLiteRow) -> Result<T, DrizzleError>) -> Self {
        Self {
            sql: sql.into(),
            decode,
        }
    }

    fn on(name: &str, target: &str, decode: fn(&SQLiteRow) -> Result<T, DrizzleError>) -> Self {
        Self::new(format!("PRAGMA {name}({})", quote_name(target)), decode)
    }
}

impl<T> fmt::Debug for Inspect<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Inspect").field(&self.sql).finish()
    }
}

impl<T> Sealed for Inspect<T> {}

impl<T> PragmaStatement for Inspect<T> {
    type Output = Vec<T>;

    fn query_sql(&self) -> String {
        self.sql.clone()
    }

    fn decode(&self, rows: Vec<SQLiteRow>) -> Result<Vec<T>, DrizzleError> {
        rows.iter().map(self.decode).collect()
    }
}

impl<T> TransactionPragma for Inspect<T> {}

/// One column of a table, from [`table_info`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColumnInfo {
    /// The column's position, counting from zero.
    pub position: u32,
    /// The column's name.
    pub name: String,
    /// The declared type, empty when the column has none.
    pub declared_type: String,
    /// Whether the column is declared `NOT NULL`.
    pub not_null: bool,
    /// The default as SQL text, such as `'draft'` or `CURRENT_TIMESTAMP`.
    pub default: Option<String>,
    /// The column's position in the primary key, counting from one.
    pub primary_key: Option<u32>,
    /// Whether the column is generated or hidden. [`table_info`] lists only
    /// [`ColumnKind::Normal`] columns; [`table_xinfo`] lists them all.
    pub kind: ColumnKind,
}

/// What kind of column a [`ColumnInfo`] describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColumnKind {
    /// An ordinary column.
    Normal,
    /// A hidden column of a virtual table.
    Hidden,
    /// A `GENERATED ALWAYS AS (..) VIRTUAL` column.
    VirtualGenerated,
    /// A `GENERATED ALWAYS AS (..) STORED` column.
    StoredGenerated,
}

fn column_info(row: &SQLiteRow) -> Result<ColumnInfo, DrizzleError> {
    Ok(ColumnInfo {
        position: row.get(0)?,
        name: row.get(1)?,
        declared_type: row.get(2)?,
        not_null: row.get(3)?,
        default: row.get(4)?,
        primary_key: Some(row.get(5)?).filter(|&position| position != 0),
        kind: ColumnKind::Normal,
    })
}

fn column_xinfo(row: &SQLiteRow) -> Result<ColumnInfo, DrizzleError> {
    Ok(ColumnInfo {
        kind: match row.get::<i64>(6)? {
            0 => ColumnKind::Normal,
            1 => ColumnKind::Hidden,
            2 => ColumnKind::VirtualGenerated,
            3 => ColumnKind::StoredGenerated,
            kind => return Err(unknown("column kind", &kind.to_string())),
        },
        ..column_info(row)?
    })
}

fn unknown(what: &str, value: &str) -> DrizzleError {
    DrizzleError::ConversionError(format!("unknown {what} `{value}`").into())
}

/// Lists the columns of `table`, leaving out generated and hidden ones. An
/// unknown table has none.
pub fn table_info(table: impl AsRef<str>) -> Inspect<ColumnInfo> {
    Inspect::on("table_info", table.as_ref(), column_info)
}

/// Lists the columns of `table`, generated and hidden ones included.
pub fn table_xinfo(table: impl AsRef<str>) -> Inspect<ColumnInfo> {
    Inspect::on("table_xinfo", table.as_ref(), column_xinfo)
}

/// One table or view, from [`table_list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TableEntry {
    /// The database it is in, such as `main` or `temp`.
    pub schema: String,
    /// The table's name.
    pub name: String,
    /// What it is: `table`, `view`, `virtual` or `shadow`.
    pub kind: String,
    /// The number of columns, generated and hidden ones included.
    pub columns: u32,
    /// Whether it is a `WITHOUT ROWID` table.
    pub without_rowid: bool,
    /// Whether it is a `STRICT` table.
    pub strict: bool,
}

/// Lists the tables and views of every attached database. Needs SQLite 3.37.
pub fn table_list() -> Inspect<TableEntry> {
    Inspect::new("PRAGMA table_list", |row| {
        Ok(TableEntry {
            schema: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            columns: row.get(3)?,
            without_rowid: row.get(4)?,
            strict: row.get(5)?,
        })
    })
}

/// One index of a table, from [`index_list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndexEntry {
    /// The index's name.
    pub name: String,
    /// Whether the index is unique.
    pub unique: bool,
    /// Why the index exists.
    pub origin: IndexOrigin,
    /// Whether the index has a `WHERE` clause.
    pub partial: bool,
}

/// Why an index exists, from [`index_list`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum IndexOrigin {
    /// A `CREATE INDEX` statement.
    CreateIndex,
    /// A `UNIQUE` constraint.
    Unique,
    /// A `PRIMARY KEY` constraint.
    PrimaryKey,
}

/// Lists the indexes of `table`.
pub fn index_list(table: impl AsRef<str>) -> Inspect<IndexEntry> {
    Inspect::on("index_list", table.as_ref(), |row| {
        Ok(IndexEntry {
            name: row.get(1)?,
            unique: row.get(2)?,
            origin: match row.get::<String>(3)?.as_str() {
                "c" => IndexOrigin::CreateIndex,
                "u" => IndexOrigin::Unique,
                "pk" => IndexOrigin::PrimaryKey,
                origin => return Err(unknown("index origin", origin)),
            },
            partial: row.get(4)?,
        })
    })
}

/// One key column of an index, from [`index_info`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndexColumn {
    /// The column's position in the index, counting from zero.
    pub position: u32,
    /// The column's name, or `None` for the rowid or an expression.
    pub name: Option<String>,
}

/// Lists the key columns of `index`.
pub fn index_info(index: impl AsRef<str>) -> Inspect<IndexColumn> {
    Inspect::on("index_info", index.as_ref(), |row| {
        Ok(IndexColumn {
            position: row.get(0)?,
            name: row.get(2)?,
        })
    })
}

/// One column of a foreign key, from [`foreign_key_list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ForeignKeyColumn {
    /// Which foreign key of the table this belongs to. The columns of a
    /// composite key share it.
    pub id: u32,
    /// The column's position in the key, counting from zero.
    pub position: u32,
    /// The referenced table.
    pub references: String,
    /// The referencing column.
    pub from: String,
    /// The referenced column, or `None` when the key names none and uses the
    /// referenced table's primary key.
    pub to: Option<String>,
    /// The `ON UPDATE` action, such as `CASCADE` or `NO ACTION`.
    pub on_update: String,
    /// The `ON DELETE` action.
    pub on_delete: String,
}

/// Lists the columns of the foreign keys declared on `table`.
pub fn foreign_key_list(table: impl AsRef<str>) -> Inspect<ForeignKeyColumn> {
    Inspect::on("foreign_key_list", table.as_ref(), |row| {
        Ok(ForeignKeyColumn {
            id: row.get(0)?,
            position: row.get(1)?,
            references: row.get(2)?,
            from: row.get(3)?,
            to: row.get(4)?,
            on_update: row.get(5)?,
            on_delete: row.get(6)?,
        })
    })
}

/// A row whose foreign key matches nothing, from [`foreign_key_check`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ForeignKeyViolation {
    /// The table holding the row.
    pub table: String,
    /// The row's rowid, or `None` in a `WITHOUT ROWID` table.
    pub rowid: Option<i64>,
    /// The table the row should reference.
    pub references: String,
    /// The [`ForeignKeyColumn::id`] of the key that failed.
    pub foreign_key: u32,
}

fn violation(row: &SQLiteRow) -> Result<ForeignKeyViolation, DrizzleError> {
    Ok(ForeignKeyViolation {
        table: row.get(0)?,
        rowid: row.get(1)?,
        references: row.get(2)?,
        foreign_key: row.get(3)?,
    })
}

/// Finds the rows of every table whose foreign keys match nothing.
pub fn foreign_key_check() -> Inspect<ForeignKeyViolation> {
    Inspect::new("PRAGMA foreign_key_check", violation)
}

/// Finds the rows of `table` whose foreign keys match nothing.
pub fn foreign_key_check_table(table: impl AsRef<str>) -> Inspect<ForeignKeyViolation> {
    Inspect::on("foreign_key_check", table.as_ref(), violation)
}

/// One attached database, from [`database_list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DatabaseEntry {
    /// The name it is attached as, `main` for the first.
    pub name: String,
    /// The file it is stored in, or `None` for an in-memory or temporary one.
    pub file: Option<String>,
}

/// Lists the databases attached to the connection.
pub fn database_list() -> Inspect<DatabaseEntry> {
    Inspect::new("PRAGMA database_list", |row| {
        Ok(DatabaseEntry {
            name: row.get(1)?,
            file: row
                .get::<Option<String>>(2)?
                .filter(|file| !file.is_empty()),
        })
    })
}

/// Lists the options SQLite was compiled with, without their `SQLITE_` prefix.
pub fn compile_options() -> Inspect<String> {
    Inspect::new("PRAGMA compile_options", |row| row.get(0))
}

/// Looks for corruption, and for rows that break `NOT NULL`, `CHECK` and
/// `UNIQUE`. Returns the problems found, so an empty list means none.
///
/// It does not check foreign keys; see [`foreign_key_check`].
pub const fn integrity_check() -> Check {
    Check("PRAGMA integrity_check")
}

/// Like [`integrity_check`], but faster: it does not compare indexes with
/// their tables or check `UNIQUE`.
pub const fn quick_check() -> Check {
    Check("PRAGMA quick_check")
}

/// Made by [`integrity_check`] and [`quick_check`].
#[derive(Debug, Clone, Copy)]
#[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
pub struct Check(&'static str);

impl Sealed for Check {}

impl PragmaStatement for Check {
    type Output = Vec<String>;

    fn query_sql(&self) -> String {
        self.0.into()
    }

    fn decode(&self, rows: Vec<SQLiteRow>) -> Result<Vec<String>, DrizzleError> {
        let problems: Vec<String> = rows
            .iter()
            .map(|row| row.get(0))
            .collect::<Result<_, _>>()?;
        Ok(if problems == ["ok"] {
            Vec::new()
        } else {
            problems
        })
    }
}

impl TransactionPragma for Check {}

/// The outcome of a [`wal_checkpoint`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WalCheckpoint {
    /// Whether another connection kept the checkpoint from finishing.
    pub busy: bool,
    /// The pages written to the WAL file, or `None` when the database is not in
    /// WAL mode.
    pub wal_pages: Option<u32>,
    /// The pages of the WAL file copied into the database, or `None` when the
    /// database is not in WAL mode.
    pub checkpointed_pages: Option<u32>,
}

/// Copies the WAL file into the database.
pub const fn wal_checkpoint(mode: WalCheckpointMode) -> Checkpoint {
    Checkpoint(mode)
}

/// Made by [`wal_checkpoint`]. It cannot run inside a transaction, where the
/// database is locked.
#[derive(Debug, Clone)]
#[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
pub struct Checkpoint(WalCheckpointMode);

impl Sealed for Checkpoint {}

impl PragmaStatement for Checkpoint {
    type Output = WalCheckpoint;

    fn query_sql(&self) -> String {
        format!("PRAGMA wal_checkpoint({})", self.0.name())
    }

    fn decode(&self, rows: Vec<SQLiteRow>) -> Result<WalCheckpoint, DrizzleError> {
        let row = rows
            .first()
            .ok_or_else(|| DrizzleError::Other("PRAGMA wal_checkpoint returned no row".into()))?;
        // SQLite reports -1 pages outside WAL mode.
        let pages = |index| row.get::<i64>(index).map(|pages| u32::try_from(pages).ok());
        Ok(WalCheckpoint {
            busy: row.get(0)?,
            wal_pages: pages(1)?,
            checkpointed_pages: pages(2)?,
        })
    }
}

/// Runs `ANALYZE` on the tables that would benefit. SQLite recommends it
/// before closing a connection, or every few hours on a long-lived one.
pub fn optimize() -> Maintenance {
    Maintenance("PRAGMA optimize".into())
}

/// Frees as much of the connection's memory as possible.
pub fn shrink_memory() -> Maintenance {
    Maintenance("PRAGMA shrink_memory".into())
}

/// Returns up to `pages` unused pages to the file system, or all of them. It
/// does nothing unless [`AUTO_VACUUM`](super::AUTO_VACUUM) is
/// [`Incremental`](super::AutoVacuum::Incremental).
pub fn incremental_vacuum(pages: Option<u32>) -> Maintenance {
    Maintenance(pages.map_or_else(
        || "PRAGMA incremental_vacuum".into(),
        |pages| format!("PRAGMA incremental_vacuum({pages})"),
    ))
}

/// A PRAGMA that does work and returns nothing; made by [`optimize`],
/// [`shrink_memory`] and [`incremental_vacuum`].
#[derive(Debug, Clone)]
#[must_use = "a PRAGMA does nothing until it runs (`db.pragma(..)`)"]
pub struct Maintenance(String);

impl Sealed for Maintenance {}

impl PragmaStatement for Maintenance {
    type Output = ();

    fn query_sql(&self) -> String {
        self.0.clone()
    }

    fn decode(&self, _rows: Vec<SQLiteRow>) -> Result<(), DrizzleError> {
        Ok(())
    }
}

impl TransactionPragma for Maintenance {}
