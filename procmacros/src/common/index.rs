//! Index structs (`struct UsersEmailIdx(Users::email);`), shared by the
//! dialects' index macros.

use crate::paths::{core as core_paths, std as std_paths};
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, quote};
use syn::{DeriveInput, Error, ExprPath, Field, Fields, Result, Type, Visibility};

/// The fields of an index struct with the table columns they name. All of
/// them belong to one table, which is returned with them.
pub fn index_columns<'a>(
    input: &'a DeriveInput,
    macro_name: &str,
) -> Result<(Type, Vec<(&'a Field, ExprPath)>)> {
    let syn::Data::Struct(syn::DataStruct {
        fields: Fields::Unnamed(fields),
        ..
    }) = &input.data
    else {
        return Err(Error::new_spanned(
            input,
            format!(
                "{macro_name} can only be applied to a tuple struct such as \
                 `struct UsersEmailIdx(Users::email);`"
            ),
        ));
    };

    let mut table: Option<Type> = None;
    let mut columns = Vec::new();
    for field in &fields.unnamed {
        let (column_table, column) = split_column(&field.ty)?;
        match &table {
            None => table = Some(column_table),
            Some(table) if *table == column_table => {}
            Some(_) => {
                return Err(Error::new_spanned(
                    column,
                    "all columns of an index must belong to the same table",
                ));
            }
        }
        columns.push((field, column));
    }

    let table = table.ok_or_else(|| {
        Error::new_spanned(&input.ident, "an index must have at least one column")
    })?;
    Ok((table, columns))
}

/// Splits `Users::email` into the table and the path of the column. The table
/// is every segment but the last, so `schema::Users::email` keeps its module.
fn split_column(column: &Type) -> Result<(Type, ExprPath)> {
    match column {
        Type::Path(column) if column.qself.is_none() && column.path.segments.len() >= 2 => {
            let path = column.path.clone();
            let segments = path.segments.iter().take(path.segments.len() - 1).cloned();
            let table = Type::Path(syn::TypePath {
                qself: None,
                path: syn::Path {
                    leading_colon: path.leading_colon,
                    segments: segments.collect(),
                },
            });
            let column = ExprPath {
                attrs: Vec::new(),
                qself: None,
                path,
            };
            Ok((table, column))
        }
        _ => Err(Error::new_spanned(
            column,
            "index columns must be paths such as `Users::email`",
        )),
    }
}

/// The column's name in the database, as a const expression.
pub fn column_name(column: &impl ToTokens, value: &TokenStream) -> TokenStream {
    let sql_schema = core_paths::sql_schema();
    quote! {{
        const fn column_name<'a, C: #sql_schema<'a, &'static str, #value<'a>>>(_: &C) -> &'a str {
            C::NAME
        }
        column_name(&#column)
    }}
}

/// The names of `columns` in a `CREATE INDEX` statement, double-quoted and
/// comma-separated, as arguments of `concatcp!`.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn quoted_column_list(names: &[TokenStream]) -> TokenStream {
    let parts = names.iter().enumerate().map(|(i, name)| {
        let open = if i > 0 { ", \"" } else { "\"" };
        quote!(#open, #name, "\"",)
    });
    quote!(#(#parts)*)
}

/// An index struct and what its dialect generates differently.
pub struct Index<'a> {
    pub ident: &'a Ident,
    pub vis: &'a Visibility,
    pub table: &'a Type,
    pub name: &'a str,
    /// Const expressions for the columns' names; see [`column_name`].
    pub column_names: &'a [TokenStream],
    pub unique: bool,
    pub where_clause: Option<&'a str>,
    /// The dialect's bound value and schema item types.
    pub value: TokenStream,
    pub schema_type: TokenStream,
    /// More inherent items.
    pub items: TokenStream,
    /// The `CREATE INDEX` statement as a const expression.
    pub sql: TokenStream,
    /// The body of `create_index_sql()`.
    pub create_sql: TokenStream,
    /// `SQLSchema::NAME_SCOPE`: where the index's name must be unique.
    pub name_scope: TokenStream,
}

/// Generates an index struct, its inherent items and the traits every dialect
/// implements for it.
pub fn generate_index(index: &Index) -> TokenStream {
    let Index {
        ident,
        vis,
        table,
        name,
        column_names,
        unique,
        where_clause,
        value,
        schema_type,
        items,
        sql: const_sql,
        create_sql,
        name_scope,
    } = index;
    let string = std_paths::string();
    let sql = core_paths::sql();
    let sql_schema = core_paths::sql_schema();
    let sql_index = core_paths::sql_index();
    let drizzle_index = core_paths::drizzle_index();
    let schema_item_tables = core_paths::schema_item_tables();
    let type_set_nil = core_paths::type_set_nil();
    let to_sql = core_paths::to_sql();
    let where_clause = where_clause.map_or_else(
        || quote!(::core::option::Option::None),
        |predicate| quote!(::core::option::Option::Some(#predicate)),
    );

    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #vis struct #ident;

        impl #ident {
            /// The indexed columns' names in the database.
            pub const COLUMN_NAMES: &'static [&'static str] = &[#(#column_names),*];

            #items

            pub const fn new() -> Self {
                Self
            }

            /// Renders the `CREATE INDEX` statement.
            pub fn create_index_sql() -> #string {
                #create_sql
            }

            /// The `CREATE INDEX` statement.
            pub const fn ddl_sql() -> &'static str {
                <Self as #sql_schema<'static, #schema_type, #value<'static>>>::SQL
            }
        }

        impl ::core::default::Default for #ident {
            fn default() -> Self {
                Self::new()
            }
        }

        impl<'a> #sql_index<'a, #schema_type, #value<'a>> for #ident {
            type Table = #table;
        }

        impl #drizzle_index for #ident {
            const INDEX_NAME: &'static str = #name;
            const COLUMN_NAMES: &'static [&'static str] = Self::COLUMN_NAMES;
            const IS_UNIQUE: bool = #unique;
            const WHERE_CLAUSE: ::core::option::Option<&'static str> = #where_clause;

            fn table_ref() -> &'static drizzle::core::TableRef {
                &<#table as drizzle::core::DrizzleTable>::TABLE_REF
            }
        }

        impl<'a> #sql_schema<'a, #schema_type, #value<'a>> for #ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type = {
                static INDEX: #ident = #ident::new();
                #schema_type::Index(&INDEX)
            };
            const SQL: &'static str = #const_sql;
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #name_scope;
        }

        impl<'a> #to_sql<'a, #value<'a>> for #ident {
            fn to_sql(&self) -> #sql<'a, #value<'a>> {
                #sql::raw(Self::create_index_sql())
            }
        }

        impl #schema_item_tables for #ident {
            type Tables = #type_set_nil;
        }
    }
}

/// `NAME_SCOPE` where index names are unique per schema, which is where the
/// table's own name is.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn name_scope_of_table(table: &Type, name: &str) -> TokenStream {
    let table_name_scope = super::generators::table_name_scope(table);
    quote! {
        match #table_name_scope {
            ::core::option::Option::Some((scope, _)) => ::core::option::Option::Some((scope, #name)),
            ::core::option::Option::None => ::core::option::Option::None,
        }
    }
}

/// Lets a unique index be the target of `ON CONFLICT`. `CREATE UNIQUE INDEX`
/// makes no constraint, so the index is not one `ON CONSTRAINT` can name.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn unique_index_conflict_target(index: &Index) -> TokenStream {
    let Index { ident, table, .. } = index;
    if !index.unique {
        return TokenStream::new();
    }
    let conflict_target = core_paths::conflict_target();
    let drizzle_index = core_paths::drizzle_index();
    quote! {
        impl #conflict_target<#table> for #ident {
            fn conflict_columns(&self) -> &'static [&'static str] {
                Self::COLUMN_NAMES
            }

            fn conflict_where_clause(&self) -> ::core::option::Option<&'static str> {
                <Self as #drizzle_index>::WHERE_CLAUSE
            }
        }
    }
}
