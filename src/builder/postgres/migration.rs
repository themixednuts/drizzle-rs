//! What the PostgreSQL drivers share to migrate and introspect a database.
//!
//! Each driver runs the queries; the text, row decoding and errors live here
//! or in `drizzle_migrations::postgres::catalog`.

use drizzle_core::error::{DrizzleError, Result, postgres_message};
use drizzle_migrations::{
    AppliedMigrationMetadata, DiffOptions, Migration, Migrations, MigratorError, Plan, RenameHints,
    postgres::{
        PostgresSnapshot,
        catalog::{CatalogQuery, Error, Row},
        introspect::{RawIntrospection, assemble_ddl},
    },
    repair::{self, postgres::CatalogRows},
    schema::Snapshot,
};

/// Lists the columns of the tracking table `$1.$2`.
pub(super) const TRACKING_COLUMNS_QUERY: &str = "SELECT column_name FROM information_schema.columns WHERE table_schema = $1 AND table_name = $2";

/// Lists the rows of a tracking table from before `name` was recorded.
pub(super) fn legacy_rows_sql(set: &Migrations) -> String {
    format!(
        "SELECT id::bigint, hash, created_at FROM {} ORDER BY id ASC",
        set.table_ident_sql()
    )
}

/// Reads the first column of every row as text.
pub(super) fn names(rows: &[Row]) -> Result<Vec<String>> {
    Ok(rows
        .iter()
        .map(|row| row.try_get(0))
        .collect::<core::result::Result<_, Error>>()?)
}

/// The columns a tracking table still lacks.
#[derive(Clone, Copy)]
pub(super) struct TrackingColumns {
    has_name: bool,
    has_applied_at: bool,
}

impl TrackingColumns {
    /// Reads the rows of [`TRACKING_COLUMNS_QUERY`].
    pub(super) fn read(rows: &[Row]) -> Result<Self> {
        // Check each column: an earlier, non-transactional upgrade may have
        // added `name` and died before adding `applied_at`.
        let columns = names(rows)?;
        let has = |name: &str| columns.iter().any(|column| column == name);
        Ok(Self {
            has_name: has("name"),
            has_applied_at: has("applied_at"),
        })
    }

    pub(super) const fn is_current(self) -> bool {
        self.has_name && self.has_applied_at
    }

    /// The batch that adds the missing columns and backfills them from
    /// `rows`, the result of [`legacy_rows_sql`].
    ///
    /// Run it as one simple-query batch: that is a single implicit
    /// transaction, so all of it lands or none.
    pub(super) fn upgrade_sql(self, set: &Migrations, rows: &[Row]) -> Result<String> {
        let applied = rows
            .iter()
            .map(|row| {
                Ok(AppliedMigrationMetadata {
                    id: row.try_get::<_, Option<i64>>(0).ok().flatten(),
                    hash: row.try_get(1)?,
                    created_at: row.try_get(2)?,
                })
            })
            .collect::<core::result::Result<Vec<_>, Error>>()?;
        let matched = drizzle_migrations::match_applied_migration_metadata(set.all(), &applied)
            .map_err(migrator_error)?;
        Ok(set
            .tracking_upgrade_sql(self.has_name, self.has_applied_at, &matched)
            .join(";\n"))
    }
}

/// The interrupted migrations among `dirty_rows` (the result of
/// `Migrations::dirty_names_sql`), or an error naming them unless `repair`.
pub(super) fn interrupted(
    set: &Migrations,
    dirty_rows: &[Row],
    repair: bool,
) -> Result<Vec<Migration>> {
    let dirty = names(dirty_rows)?;
    if !repair && let Some(error) = set.interrupted_migration_error(&dirty) {
        return Err(migrator_error(error));
    }
    Ok(set
        .resolve_dirty_migrations(&dirty)
        .map_err(migrator_error)?
        .into_iter()
        .cloned()
        .collect())
}

/// The statements of `migration` that the live database still lacks.
pub(super) fn repair_statements(
    set: &Migrations,
    migration: &Migration,
    live: &CatalogRows,
) -> Result<Vec<String>> {
    repair::plan(migration, &repair::postgres::catalog(live))
        .into_executable(&set.table_ident_sql())
        .map_err(migrator_error)
}

/// Assembles introspected rows into a snapshot.
pub(super) fn snapshot(raw: RawIntrospection) -> Snapshot {
    let mut snapshot = PostgresSnapshot::new();
    for entity in assemble_ddl(raw).to_entities() {
        snapshot.add_entity(entity);
    }
    Snapshot::Postgres(snapshot)
}

fn migrator_error(error: MigratorError) -> DrizzleError {
    DrizzleError::Other(error.to_string().into())
}

/// Error for a failed catalog query.
pub(super) fn catalog_error<T>(query: &CatalogQuery<T>, error: &Error) -> DrizzleError {
    server_error(&format!("Failed to query {}", query.label), error)
}

/// Error for a failed migration statement.
pub(super) fn statement_error(
    migration: &Migration,
    statement: &str,
    error: &Error,
) -> DrizzleError {
    server_error(
        &format!(
            "migration `{}` failed\n  statement: {}\n  error",
            migration.tag(),
            statement.trim()
        ),
        error,
    )
}

/// `context`, then the server's message.
pub(super) fn server_error(context: &str, error: &Error) -> DrizzleError {
    DrizzleError::Other(format!("{context}: {}", postgres_message(error)).into())
}

/// The schemas whose objects a push compares, or `None` for all of them.
///
/// Reading only these matters: some catalog functions fail when another
/// session drops the object they read.
pub(super) fn push_schemas(desired: &Snapshot, renames: &RenameHints) -> Option<Vec<String>> {
    let Snapshot::Postgres(desired) = desired else {
        return None;
    };
    let mut schemas = desired.schema_names();
    schemas.extend(renames.schema_renames.iter().map(|hint| hint.from.clone()));
    (!schemas.is_empty()).then_some(schemas)
}

/// Plans the change from the introspected `live` to `desired`.
pub(super) fn plan_push(live: Snapshot, desired: &Snapshot, renames: &RenameHints) -> Result<Plan> {
    let live = match (live, desired) {
        (Snapshot::Postgres(live), Snapshot::Postgres(desired)) => {
            Snapshot::Postgres(live.prepare_for_push(desired, renames))
        }
        (live, _) => live,
    };
    let options = DiffOptions::new().with_renames(renames.clone());
    drizzle_migrations::diff_with(&live, desired, &options)
        .map_err(|error| DrizzleError::Other(error.to_string().into()))
}
