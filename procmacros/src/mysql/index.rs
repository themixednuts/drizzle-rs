//! `#[MySQLIndex]`.

use drizzle_migrations::attributes::mysql::{IndexAttributes, IndexColumnAttributes};
use drizzle_migrations::attributes::{IndexColumnKeys, index_name};
use drizzle_types::Dialect;
use drizzle_types::mysql::ddl::{IndexAlgorithm, IndexLock, IndexMethod};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, ExprPath, Result};

use super::table::MySQL;
use super::variant;
use crate::common::const_sql::ConstSql;
use crate::common::ddl::quoted;
use crate::common::generators::name_scope_in_table;
use crate::common::index::{self, Index};
use crate::common::names::{column_name, table_name};
use crate::common::table::{TableDialect, option};

pub fn expand(attrs: IndexAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let IndexAttributes {
        name,
        unique,
        using,
        algorithm,
        lock,
        markers,
    } = attrs;
    let ident = &input.ident;
    let (table, columns) = index::columns::<MySQL>(input)?;
    let parts = columns
        .into_iter()
        .map(|(field, column)| {
            let attrs = IndexColumnAttributes::from_field(field)?;
            Ok(KeyPart { column, attrs })
        })
        .collect::<Result<Vec<_>>>()?;
    let value = MySQL::value_type();
    let name = name.unwrap_or_else(|| index_name(ident, Dialect::MySQL));
    let column_names: Vec<_> = parts
        .iter()
        .map(|part| column_name::<MySQL>(&part.column))
        .collect();

    let kind = if unique { "UNIQUE INDEX" } else { "INDEX" };
    let clause = |clause: &str, value: Option<&str>| {
        value.map_or_else(String::new, |value| format!(" {clause}{value}"))
    };
    let mut sql = ConstSql::from(format!(
        "CREATE {kind} {}{} ON ",
        quoted::<MySQL>(&name),
        clause("USING ", using.map(IndexMethod::sql)),
    ));
    sql.append(table_name::<MySQL>(&table, MySQL::QUOTE))
        .push(" (")
        .append(ConstSql::join(parts.iter().map(KeyPart::sql), ", "))
        .push(")")
        .push(&clause("ALGORITHM=", algorithm.map(IndexAlgorithm::sql)))
        .push(&clause("LOCK=", lock.map(IndexLock::sql)))
        .push(";");

    let index = Index {
        ident,
        vis: &input.vis,
        markers: &markers,
        table: &table,
        name: &name,
        column_names: &column_names,
        unique,
        where_clause: None,
        module: MySQL::module(),
        value,
        schema_type: MySQL::schema_type(),
        sql: quote!(#sql),
        name_scope: name_scope_in_table("index", &table, &name),
    };
    let index_impls = index::generate_index(&index);
    let key_parts = parts
        .iter()
        .zip(&column_names)
        .map(|(part, column)| part.metadata(column));
    let method = option(using.map(|value| variant("IndexMethod", &value)));
    let algorithm = option(algorithm.map(|value| variant("IndexAlgorithm", &value)));
    let lock = option(lock.map(|value| variant("IndexLock", &value)));
    Ok(quote! {
        #index_impls

        impl drizzle::mysql::index::MySQLIndexInfo for #ident {
            fn key_parts(&self) -> &'static [drizzle::mysql::index::IndexColumn] {
                const { &[#(#key_parts),*] }
            }
            fn method(&self) -> ::core::option::Option<drizzle::mysql::index::IndexMethod> {
                #method
            }
            fn algorithm(&self) -> ::core::option::Option<drizzle::mysql::index::IndexAlgorithm> {
                #algorithm
            }
            fn lock(&self) -> ::core::option::Option<drizzle::mysql::index::IndexLock> {
                #lock
            }
        }
    })
}

/// A column in the index and its `#[index(...)]` options.
struct KeyPart {
    column: ExprPath,
    attrs: IndexColumnAttributes,
}

impl KeyPart {
    fn sql(&self) -> ConstSql {
        let column = &self.column;
        let mut sql = ConstSql::default();
        match (&self.attrs.expression, self.attrs.prefix) {
            (Some(expression), _) => {
                sql.push(&format!("({expression})"));
            }
            (None, Some(length)) => {
                sql.push_name(
                    quote!(drizzle::mysql::index::prefix_column(&#column)),
                    MySQL::QUOTE,
                )
                .push(&format!("({length})"));
            }
            (None, None) => {
                sql.push_name(
                    quote!(drizzle::mysql::index::whole_column(&#column)),
                    MySQL::QUOTE,
                );
            }
        }
        sql.push(match self.attrs.ascending {
            Some(true) => " ASC",
            Some(false) => " DESC",
            None => "",
        });
        sql
    }

    /// The `IndexColumn`, whose column has the name `column`.
    fn metadata(&self, column: &TokenStream) -> TokenStream {
        let is_expression = self.attrs.expression.is_some();
        let expression = match &self.attrs.expression {
            Some(expression) => quote!(#expression),
            None => column.clone(),
        };
        let length = option(self.attrs.prefix);
        let ascending = option(self.attrs.ascending);
        quote! {
            drizzle::mysql::index::IndexColumn {
                expression: drizzle::core::alloc::borrow::Cow::Borrowed(#expression),
                is_expression: #is_expression,
                length: #length,
                ascending: #ascending,
            }
        }
    }
}
