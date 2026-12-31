//! SQLite DDL entity types (re-exported from `drizzle_types::sqlite::ddl`)
//! plus a result type used when parsing `CREATE TABLE` SQL during
//! introspection.

// Re-export everything from drizzle_types::sqlite::ddl
pub use drizzle_types::sqlite::ddl::*;

/// The `GENERATED ALWAYS AS` clause of a column.
#[derive(Debug, Clone)]
pub struct ParsedGenerated {
    /// The expression, such as `first_name || ' ' || last_name`.
    pub expression: String,
    pub gen_type: GeneratedType,
}
