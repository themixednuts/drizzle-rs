//! SQLite DDL entity types (re-exported from `drizzle_types::sqlite::ddl`)
//! plus a result type used when parsing `CREATE TABLE` SQL during
//! introspection.

// Re-export everything from drizzle_types::sqlite::ddl
pub use drizzle_types::sqlite::ddl::*;

/// Parsed generated column information from CREATE TABLE SQL
#[derive(Debug, Clone)]
pub struct ParsedGenerated {
    /// SQL expression for generation (e.g., "`first_name` || ' ' || `last_name`")
    pub expression: String,
    /// Generation type: stored or virtual
    pub gen_type: GeneratedType,
}
