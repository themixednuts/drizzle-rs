//! `#[PostgresIndex]`.

use drizzle_migrations::attributes::postgres::{IndexAttributes, IndexColumnAttributes};
use drizzle_migrations::attributes::{IndexColumnKeys, index_name};
use drizzle_types::Dialect;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Result};

use super::table::Postgres;
use crate::common::const_sql::ConstSQL;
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
    let parts = columns
        .iter()
        .zip(&column_names)
        .map(|((field, _), name)| {
            let attrs = IndexColumnAttributes::from_field(field)?;
            Ok(KeyPart { name, attrs })
        })
        .collect::<Result<Vec<_>>>()?;

    let kind = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let concurrently = if concurrent { "CONCURRENTLY " } else { "" };
    let using = method.map(|method| format!(" USING {method}"));
    let mut sql = ConstSQL::from(format!(
        "CREATE {kind} {concurrently}{} ON ",
        quoted::<Postgres>(&name)
    ));
    sql.append(table_name::<Postgres>(&table, Postgres::QUOTE))
        .push(&using.unwrap_or_default())
        .push(" (")
        .append(ConstSQL::join(parts.iter().map(KeyPart::sql), ", "))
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
    let conflict_keys = ConstSQL::join(parts.iter().map(KeyPart::key), ", ");
    let conflict_target = index::unique_index_conflict_target(&index, &conflict_keys);
    let key_parts = parts.iter().map(KeyPart::metadata);
    let method = option(method);
    Ok(quote! {
        #index_impls
        #conflict_target

        impl drizzle::postgres::common::PostgresIndexInfo for #ident {
            fn key_parts(&self) -> &'static [drizzle::postgres::common::IndexColumnDef] {
                const { &[#(#key_parts),*] }
            }
            fn method(&self) -> ::core::option::Option<&'static str> {
                #method
            }
            fn is_concurrent(&self) -> bool {
                #concurrent
            }
        }
    })
}

/// A column in the index and its `#[index(...)]` options.
struct KeyPart<'a> {
    name: &'a TokenStream,
    attrs: IndexColumnAttributes,
}

impl KeyPart<'_> {
    /// The column or the expression in parentheses, and its collation.
    fn key(&self) -> ConstSQL {
        let expression = self.attrs.expression.as_ref();
        let mut key = index::key_sql(self.name, expression.map(|sql| format!("({sql})")));
        if let Some(collate) = &self.attrs.collate {
            key.push(" COLLATE ")
                .append(ConstSQL::from(&**collate).quoted('"'));
        }
        key
    }

    fn ascending(&self) -> bool {
        self.attrs.ascending.unwrap_or(true)
    }

    fn sql(&self) -> ConstSQL {
        let mut sql = self.key();
        if let Some(opclass) = &self.attrs.opclass {
            sql.push(" ").push(opclass);
        }
        sql.push(if self.ascending() { "" } else { " DESC" })
            .push(match self.attrs.nulls_first {
                Some(true) => " NULLS FIRST",
                Some(false) => " NULLS LAST",
                None => "",
            });
        sql
    }

    /// The `IndexColumnDef`.
    fn metadata(&self) -> TokenStream {
        // Migrations take a column with a collation for an expression.
        let (value, is_expression) = match (&self.attrs.expression, &self.attrs.collate) {
            (_, Some(_)) => {
                let key = self.key();
                (quote!(#key), true)
            }
            (Some(sql), None) => (quote!(#sql), true),
            (None, None) => (self.name.clone(), false),
        };
        let ascending = self.ascending();
        let nulls_first = self.attrs.nulls_first.unwrap_or(!ascending);
        let opclass = self.attrs.opclass.as_ref();
        let opclass =
            option(opclass.map(|name| quote!(drizzle::postgres::common::OpclassDef::new(#name))));
        quote! {
            drizzle::postgres::common::IndexColumnDef {
                value: #value,
                is_expression: #is_expression,
                asc: #ascending,
                nulls_first: #nulls_first,
                opclass: #opclass,
            }
        }
    }
}
