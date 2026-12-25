//! Names of tables and columns whose macros expand elsewhere, which only
//! constant expressions know.

use drizzle_types::Dialect;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

use super::const_sql::ConstSql;
use super::table::{TableDialect, dialect};

/// The name of `column` in the database, whatever its `#[column(name = ...)]`
/// says.
pub fn column_name<D: TableDialect>(column: &impl ToTokens) -> TokenStream {
    let value = D::value_type();
    quote!(drizzle::core::column_name::<_, #value<'static>>(&#column))
}

/// The quoted name of `table` with its schema, unless that is the one a
/// statement finds without its name.
pub fn table_name<D: TableDialect>(table: &impl ToTokens, quote: char) -> ConstSql {
    let table = quote!(<#table as drizzle::core::DrizzleTable>);
    let mut sql = ConstSql::default();
    if dialect::<D>() != Dialect::SQLite {
        let default_schema = D::DEFAULT_SCHEMA;
        let mut prefix = ConstSql::default();
        prefix.push_name(quote!(SCHEMA), quote).push(".");
        sql.push_const(quote! {{
            const SCHEMA: &str = drizzle::core::other_schema(#table::SCHEMA, #default_schema);
            if SCHEMA.is_empty() { "" } else { #prefix }
        }});
    }
    sql.push_name(quote!(#table::NAME), quote);
    sql
}
