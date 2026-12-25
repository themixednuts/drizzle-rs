//! `#[PostgresIndex]`.

use drizzle_migrations::attributes::index_name;
use drizzle_migrations::attributes::postgres::IndexAttributes;
use drizzle_types::Dialect;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Result};

use super::table::Postgres;
use crate::common::const_sql::ConstSql;
use crate::common::ddl::quoted;
use crate::common::index::{self, Index};
use crate::common::names::{column_name, table_name};
use crate::common::table::{TableDialect, option};

pub fn expand(attrs: IndexAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let IndexAttributes {
        name,
        unique,
        concurrent,
        method,
        where_clause,
        markers,
    } = attrs;
    let ident = &input.ident;
    let (table, columns) = index::columns::<Postgres>(input)?;
    let value = Postgres::value_type();
    let name = name.unwrap_or_else(|| index_name(ident, Dialect::PostgreSQL));
    let column_names: Vec<_> = columns
        .iter()
        .map(|(_, column)| column_name::<Postgres>(column))
        .collect();

    let kind = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let concurrently = if concurrent { "CONCURRENTLY " } else { "" };
    let using = method.map(|method| format!(" USING {method}"));
    let mut sql = ConstSql::from(format!(
        "CREATE {kind} {concurrently}{} ON ",
        quoted::<Postgres>(&name)
    ));
    sql.append(table_name::<Postgres>(&table, Postgres::QUOTE))
        .push(&using.unwrap_or_default())
        .push(" (")
        .append(index::quoted_columns(&column_names))
        .push(")");
    if let Some(predicate) = &where_clause {
        sql.push(" WHERE ").push(predicate);
    }
    sql.push(";");

    let index = Index {
        ident,
        vis: &input.vis,
        markers: &markers,
        table: &table,
        name: &name,
        column_names: &column_names,
        unique,
        where_clause: where_clause.as_deref(),
        module: Postgres::module(),
        value,
        schema_type: Postgres::schema_type(),
        sql: quote!(#sql),
        name_scope: index::name_scope_of_table(&table, &name),
    };
    let index_impls = index::generate_index(&index);
    let conflict_target = index::unique_index_conflict_target(&index);
    let method = option(method);
    Ok(quote! {
        #index_impls
        #conflict_target

        impl drizzle::postgres::common::PostgresIndexInfo for #ident {
            fn method(&self) -> ::core::option::Option<&'static str> {
                #method
            }
            fn is_concurrent(&self) -> bool {
                #concurrent
            }
        }
    })
}
