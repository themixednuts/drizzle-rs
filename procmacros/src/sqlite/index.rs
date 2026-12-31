//! `#[SQLiteIndex]`.

use drizzle_migrations::attributes::sqlite::{IndexAttributes, IndexColumnAttributes};
use drizzle_migrations::attributes::{IndexColumnKeys, index_name};
use drizzle_types::Dialect;
use drizzle_types::parens::parenthesize;
use drizzle_types::sqlite::ddl::collation_sql;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Result};

use super::table::SQLite;
use crate::common::const_sql::ConstSQL;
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
    let parts = columns
        .iter()
        .zip(&column_names)
        .map(|((field, _), name)| KeyPart::new(IndexColumnAttributes::from_field(field)?, name))
        .collect::<Result<Vec<_>>>()?;

    let kind = if attrs.unique {
        "UNIQUE INDEX"
    } else {
        "INDEX"
    };
    let mut sql = ConstSQL::from(format!(
        "CREATE {kind} \"{}\" ON ",
        name.replace('"', "\"\"")
    ));
    sql.append(table_name::<SQLite>(&table, SQLite::QUOTE))
        .push(" (")
        .append(ConstSQL::join(parts.iter().map(KeyPart::sql), ", "))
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
    let conflict_keys = ConstSQL::join(parts.iter().map(|part| part.key.clone()), ", ");
    let conflict_target = index::unique_index_conflict_target(&index, &conflict_keys);
    let ident = &input.ident;
    let key_parts = parts.iter().map(KeyPart::metadata);
    Ok(quote! {
        #index_impls
        #conflict_target

        impl drizzle::sqlite::common::SQLiteIndexInfo for #ident {
            fn key_parts(&self) -> &'static [drizzle::sqlite::common::IndexColumnDef] {
                const { &[#(#key_parts),*] }
            }
        }
    })
}

/// A column in the index and its `#[index(...)]` options.
struct KeyPart<'a> {
    name: &'a TokenStream,
    /// The column or expression, and its collation.
    key: ConstSQL,
    descending: bool,
    is_expression: bool,
}

impl<'a> KeyPart<'a> {
    fn new(attrs: IndexColumnAttributes, name: &'a TokenStream) -> Result<Self> {
        let IndexColumnAttributes {
            ascending,
            collate,
            expression,
        } = attrs;
        let descending = ascending == Some(false);
        let is_expression = descending || collate.is_some() || expression.is_some();
        // `a || b COLLATE NOCASE` is the collation of `b`.
        let expression = expression.map(|sql| match &collate {
            Some(_) => parenthesize(Dialect::SQLite, &sql).into_owned(),
            None => sql,
        });
        let mut key = index::key_sql(name, expression);
        if let Some(collate) = &collate {
            key.push(" COLLATE ").push(&collation_sql(collate));
        }
        Ok(Self {
            name,
            key,
            descending,
            is_expression,
        })
    }

    fn sql(&self) -> ConstSQL {
        let mut sql = self.key.clone();
        if self.descending {
            sql.push(" DESC");
        }
        sql
    }

    /// The `IndexColumnDef`. Migrations take a column with a collation or an
    /// order for an expression.
    fn metadata(&self) -> TokenStream {
        if self.is_expression {
            let sql = self.sql();
            quote!(drizzle::sqlite::common::IndexColumnDef::expression(#sql))
        } else {
            let name = self.name;
            quote!(drizzle::sqlite::common::IndexColumnDef::new(#name))
        }
    }
}
