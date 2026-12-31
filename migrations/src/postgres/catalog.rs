//! Reads catalog query results into [`RawIntrospection`] and the repair
//! [`Catalog`](crate::repair::Catalog).
//!
//! A driver only has to run each query of [`QUERIES`] and hand its rows back,
//! so blocking and async drivers share everything else:
//!
//! ```ignore
//! let mut raw = RawIntrospection::default();
//! for query in catalog::QUERIES {
//!     let rows = client.query(query.sql, query.params(&schemas)).await?;
//!     query.read(&rows, &mut raw)?;
//! }
//! ```

use super::ddl::Schema;
use super::introspect::{
    RawCheckInfo, RawColumnInfo, RawEnumInfo, RawForeignKeyInfo, RawIndexInfo, RawIntrospection,
    RawPolicyInfo, RawPrimaryKeyInfo, RawRoleInfo, RawSequenceInfo, RawTableInfo, RawUniqueInfo,
    RawViewInfo, action_code_to_string, parse_index_columns, queries,
};
use crate::repair::postgres as repair;
use tokio_postgres::types::ToSql;
pub use tokio_postgres::{Error, Row};

/// One catalog query, and where its rows go in `Target`.
pub struct CatalogQuery<Target = RawIntrospection> {
    /// What the query lists, for error messages.
    pub label: &'static str,
    /// The query text.
    pub sql: &'static str,
    /// Whether `$1` is the list of schemas to read.
    by_schema: bool,
    read: fn(&Row, &mut Target) -> Result<(), Error>,
}

impl<Target> CatalogQuery<Target> {
    /// The parameters to run the query with, to read only `schemas`.
    pub fn params<'a>(&self, schemas: &'a &'a [String]) -> Vec<&'a (dyn ToSql + Sync)> {
        if self.by_schema {
            vec![schemas]
        } else {
            Vec::new()
        }
    }

    /// Adds the query's rows to `target`.
    ///
    /// # Errors
    ///
    /// Returns an error when a cell does not have the expected type.
    pub fn read(&self, rows: &[Row], target: &mut Target) -> Result<(), Error> {
        rows.iter().try_for_each(|row| (self.read)(row, target))
    }
}

/// The schemas the current user can read. Run it first: its result is the
/// schema list for [`QUERIES`] when the caller names none.
pub const SCHEMAS: CatalogQuery = CatalogQuery {
    label: "schemas",
    sql: queries::SCHEMAS_QUERY,
    by_schema: false,
    read: |row, raw| {
        raw.schemas.push(Schema::new(row.try_get::<_, String>(0)?));
        Ok(())
    },
};

/// Everything but [`SCHEMAS`], in any order.
///
/// Queries that call `pg_get_indexdef`, `pg_get_viewdef` or `pg_get_expr`
/// read only the given schemas: those functions open the relation outside the
/// query's snapshot, and fail when another session drops it mid-scan.
pub const QUERIES: [CatalogQuery; 12] = [
    CatalogQuery {
        label: "tables",
        sql: queries::TABLES_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.tables.push(RawTableInfo {
                schema: row.try_get(0)?,
                name: row.try_get(1)?,
                is_rls_enabled: row.try_get(2)?,
                is_unlogged: row.try_get(3)?,
                is_temporary: row.try_get(4)?,
                tablespace: row.try_get(5)?,
                comment: row.try_get(6)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "columns",
        sql: queries::COLUMNS_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.columns.push(RawColumnInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                column_type: row.try_get(3)?,
                type_schema: row.try_get(4)?,
                not_null: row.try_get(5)?,
                default_value: row.try_get(6)?,
                is_identity: row.try_get(7)?,
                identity_type: row.try_get(8)?,
                is_generated: row.try_get(9)?,
                generated_expression: row.try_get(10)?,
                generated_stored: row.try_get(11)?,
                dimensions: row.try_get(12)?,
                comment: row.try_get(13)?,
                ordinal_position: row.try_get(14)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "enums",
        sql: queries::ENUMS_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.enums.push(RawEnumInfo {
                schema: row.try_get(0)?,
                name: row.try_get(1)?,
                values: row.try_get(2)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "sequences",
        sql: queries::SEQUENCES_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.sequences.push(RawSequenceInfo {
                schema: row.try_get(0)?,
                name: row.try_get(1)?,
                data_type: row.try_get(2)?,
                start_value: row.try_get(3)?,
                min_value: row.try_get(4)?,
                max_value: row.try_get(5)?,
                increment: row.try_get(6)?,
                cycle: row.try_get(7)?,
                cache_value: row.try_get(8)?,
                owned_by: row.try_get(9)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "views",
        sql: queries::VIEWS_QUERY,
        by_schema: true,
        read: |row, raw| {
            raw.views.push(RawViewInfo {
                schema: row.try_get(0)?,
                name: row.try_get(1)?,
                definition: row.try_get(2)?,
                is_materialized: row.try_get(3)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "indexes",
        sql: queries::INDEXES_QUERY,
        by_schema: true,
        read: |row, raw| {
            raw.indexes.push(RawIndexInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                is_unique: row.try_get(3)?,
                is_primary: row.try_get(4)?,
                method: row.try_get(5)?,
                columns: parse_index_columns(row.try_get(6)?),
                where_clause: row.try_get(7)?,
                concurrent: false,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "foreign keys",
        sql: queries::FOREIGN_KEYS_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.foreign_keys.push(RawForeignKeyInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                columns: row.try_get(3)?,
                schema_to: row.try_get(4)?,
                table_to: row.try_get(5)?,
                columns_to: row.try_get(6)?,
                on_update: action_code_to_string(row.try_get(7)?),
                on_delete: action_code_to_string(row.try_get(8)?),
                deferrable: row.try_get(9)?,
                initially_deferred: row.try_get(10)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "primary keys",
        sql: queries::PRIMARY_KEYS_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.primary_keys.push(RawPrimaryKeyInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                columns: row.try_get(3)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "unique constraints",
        sql: queries::UNIQUES_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.unique_constraints.push(RawUniqueInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                columns: row.try_get(3)?,
                nulls_not_distinct: row.try_get(4)?,
                deferrable: row.try_get(5)?,
                initially_deferred: row.try_get(6)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "check constraints",
        sql: queries::CHECKS_QUERY,
        by_schema: true,
        read: |row, raw| {
            raw.check_constraints.push(RawCheckInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                expression: row.try_get(3)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "roles",
        sql: queries::ROLES_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.roles.push(RawRoleInfo {
                name: row.try_get(0)?,
                superuser: row.try_get(1)?,
                create_db: row.try_get(2)?,
                create_role: row.try_get(3)?,
                inherit: row.try_get(4)?,
                can_login: row.try_get(5)?,
                replication: row.try_get(6)?,
                bypass_rls: row.try_get(7)?,
                conn_limit: row.try_get(8)?,
            });
            Ok(())
        },
    },
    CatalogQuery {
        label: "policies",
        sql: queries::POLICIES_QUERY,
        by_schema: false,
        read: |row, raw| {
            raw.policies.push(RawPolicyInfo {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                as_clause: row.try_get(3)?,
                for_clause: row.try_get(4)?,
                to: row.try_get(5)?,
                using: row.try_get(6)?,
                with_check: row.try_get(7)?,
            });
            Ok(())
        },
    },
];

fn pair(row: &Row) -> Result<(String, String), Error> {
    Ok((row.try_get(0)?, row.try_get(1)?))
}

fn triple(row: &Row) -> Result<(String, String, String), Error> {
    Ok((row.try_get(0)?, row.try_get(1)?, row.try_get(2)?))
}

/// The queries that fill [`repair::CatalogRows`] for a migration repair.
pub const REPAIR_QUERIES: [CatalogQuery<repair::CatalogRows>; 7] = [
    CatalogQuery {
        label: "search path",
        sql: repair::SEARCH_PATH_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.search_path.push(row.try_get(0)?);
            Ok(())
        },
    },
    CatalogQuery {
        label: "tables",
        sql: repair::TABLES_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.tables.push(pair(row)?);
            Ok(())
        },
    },
    CatalogQuery {
        label: "columns",
        sql: repair::COLUMNS_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.columns.push(triple(row)?);
            Ok(())
        },
    },
    CatalogQuery {
        label: "views",
        sql: repair::VIEWS_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.views.push(pair(row)?);
            Ok(())
        },
    },
    CatalogQuery {
        label: "indexes",
        sql: repair::INDEXES_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.indexes.push((
                row.try_get(0)?,
                row.try_get(1)?,
                row.try_get(2)?,
                row.try_get(3)?,
            ));
            Ok(())
        },
    },
    CatalogQuery {
        label: "index columns",
        sql: repair::INDEX_COLUMNS_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.index_columns.push(triple(row)?);
            Ok(())
        },
    },
    CatalogQuery {
        label: "enums",
        sql: repair::ENUMS_QUERY,
        by_schema: false,
        read: |row, rows| {
            rows.enums.push(triple(row)?);
            Ok(())
        },
    },
];
