//! Code generation helper functions for `PostgreSQL` table macros.
//!
//! These functions provide reusable trait implementation generators using
//! fully-qualified paths from the paths module.
//!
//! Note: Generic generators (`ToSQL`, `SQLColumn`, `SQLTable`, `SQLSchema`) are implemented
//! in `common::generators` and re-exported here for API stability. The functions
//! in this module delegate to the common implementations with PostgreSQL-specific types.

use crate::common::PostgresDialect;
use crate::common::generators as common_gen;
use crate::paths::postgres as postgres_paths;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

/// Generate `PostgreSQL` `ToSQL` trait implementation.
///
/// Delegates to the common generator with `PostgreSQL` dialect.
pub fn generate_to_sql(struct_ident: &impl ToTokens, body: &TokenStream) -> TokenStream {
    common_gen::generate_to_sql::<PostgresDialect>(struct_ident, body)
}

// =============================================================================
// PostgreSQL-Specific Generators
// =============================================================================

/// Generate `PostgresTable` trait implementation
pub fn generate_postgres_table(struct_ident: &impl ToTokens) -> TokenStream {
    let postgres_table = postgres_paths::postgres_table();

    quote! {
        impl<'a> #postgres_table<'a> for #struct_ident {}
    }
}

/// Generate `PostgreSQL` `SQLTable` trait implementation.
///
/// Delegates to the common generator with `PostgreSQL` dialect.
pub use common_gen::SQLTableConfig;

pub fn generate_sql_table(config: SQLTableConfig<'_>) -> TokenStream {
    common_gen::generate_sql_table::<PostgresDialect>(config)
}

/// Generate `PostgreSQL` `SQLSchema` trait implementation.
///
/// Delegates to the common generator with `PostgreSQL` dialect.
pub fn generate_sql_schema(
    struct_ident: &impl ToTokens,
    name: &TokenStream,
    r#type: &TokenStream,
    const_sql: &TokenStream,
    name_scope: Option<&TokenStream>,
) -> TokenStream {
    common_gen::generate_sql_schema::<PostgresDialect>(
        struct_ident,
        name,
        r#type,
        const_sql,
        name_scope,
    )
}
