//! `#[SQLiteIndex]`.

use drizzle_migrations::attributes::index_name;
use drizzle_migrations::attributes::sqlite::IndexAttributes;
use drizzle_types::Dialect;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Result};

use super::table::SQLite;
use crate::common::const_sql::ConstSql;
use crate::common::index::{self, Index};
use crate::common::names::{column_name, table_name};
use crate::common::table::TableDialect;

pub fn expand(attrs: IndexAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let (table, columns) = index::columns::<SQLite>(input)?;
    let value = SQLite::value_type();
    let name = attrs
        .name
        .unwrap_or_else(|| index_name(&input.ident, Dialect::SQLite));
    let column_names: Vec<_> = columns
        .iter()
        .map(|(_, column)| column_name::<SQLite>(column))
        .collect();

    let kind = if attrs.unique {
        "UNIQUE INDEX"
    } else {
        "INDEX"
    };
    let mut sql = ConstSql::from(format!(
        "CREATE {kind} \"{}\" ON ",
        name.replace('"', "\"\"")
    ));
    sql.append(table_name::<SQLite>(&table, SQLite::QUOTE))
        .push(" (")
        .append(index::quoted_columns(&column_names))
        .push(")");
    if let Some(predicate) = &attrs.where_clause {
        sql.push(" WHERE ").push(predicate);
    }
    sql.push(";");

    let index = Index {
        ident: &input.ident,
        vis: &input.vis,
        markers: &attrs.markers,
        table: &table,
        name: &name,
        column_names: &column_names,
        unique: attrs.unique,
        where_clause: attrs.where_clause.as_deref(),
        module: SQLite::module(),
        value,
        schema_type: SQLite::schema_type(),
        sql: quote!(#sql),
        name_scope: index::name_scope_of_table(&table, &name),
    };
    let index_impls = index::generate_index(&index);
    let conflict_target = index::unique_index_conflict_target(&index);
    Ok(quote! {
        #index_impls
        #conflict_target
    })
}
