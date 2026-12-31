//! Index structs (`struct UsersEmailIdx(Users::email);`), shared by the
//! dialects' index macros.

#[cfg(any(feature = "sqlite", feature = "postgres"))]
use super::const_sql::ConstSQL;
use super::generators::attr_markers;
use super::table::{TableDialect, option};
use drizzle_migrations::attributes::index_columns;
use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::{Data, DeriveInput, ExprPath, Field, Path, Result, Visibility};

/// The columns an index struct names, and their table.
pub fn columns<D: TableDialect>(input: &DeriveInput) -> Result<(Path, Vec<(&Field, ExprPath)>)> {
    let fields = match &input.data {
        Data::Struct(data) => Some(&data.fields),
        _ => None,
    };
    index_columns(&input.ident, fields)
}

/// The column in double quotes, or the expression that is in its place.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn key_sql(name: &TokenStream, expression: Option<String>) -> ConstSQL {
    expression.map_or_else(
        || {
            let mut sql = ConstSQL::default();
            sql.push_name(name, '"');
            sql
        },
        ConstSQL::from,
    )
}

/// An index struct and what its dialect generates differently.
pub struct Index<'a> {
    pub ident: &'a Ident,
    pub vis: &'a Visibility,
    /// The documentation constants of the attribute's keys.
    pub markers: &'a [Ident],
    pub table: &'a Path,
    pub name: &'a str,
    /// Const expressions for the columns' names; see [`column_name`](super::names::column_name).
    pub column_names: &'a [TokenStream],
    pub unique: bool,
    pub where_clause: Option<&'a str>,
    /// The dialect's module, bound value and schema item types.
    pub module: TokenStream,
    pub value: TokenStream,
    pub schema_type: TokenStream,
    /// The `CREATE INDEX` statement as a const expression.
    pub sql: TokenStream,
    /// `SQLSchema::NAME_SCOPE`: where the index's name must be unique.
    pub name_scope: TokenStream,
}

/// Generates an index struct, its inherent items and the traits every dialect
/// implements for it.
pub fn generate_index(index: &Index) -> TokenStream {
    let Index {
        ident,
        vis,
        markers,
        table,
        name,
        column_names,
        unique,
        where_clause,
        module,
        value,
        schema_type,
        sql,
        name_scope,
    } = index;
    let where_clause = option(*where_clause);
    let markers = attr_markers("INDEX_", ident, module, markers);

    quote! {
        #markers

        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #vis struct #ident;

        impl #ident {
            /// The indexed columns' names in the database.
            pub const COLUMN_NAMES: &'static [&'static str] = &[#(#column_names),*];

            pub const fn new() -> Self {
                Self
            }

            /// The `CREATE INDEX` statement.
            pub const fn ddl_sql() -> &'static str {
                <Self as drizzle::core::SQLSchema<'static, #schema_type, #value<'static>>>::SQL
            }
        }

        impl ::core::default::Default for #ident {
            fn default() -> Self {
                Self::new()
            }
        }

        impl<'a> drizzle::core::SQLIndex<'a, #schema_type, #value<'a>> for #ident {
            type Table = #table;
        }

        impl drizzle::core::DrizzleIndex for #ident {
            const INDEX_NAME: &'static str = #name;
            const COLUMN_NAMES: &'static [&'static str] = Self::COLUMN_NAMES;
            const IS_UNIQUE: bool = #unique;
            const WHERE_CLAUSE: ::core::option::Option<&'static str> = #where_clause;

            fn table_ref() -> &'static drizzle::core::TableRef {
                &<#table as drizzle::core::DrizzleTable>::TABLE_REF
            }
        }

        impl<'a> drizzle::core::SQLSchema<'a, #schema_type, #value<'a>> for #ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type = {
                static INDEX: #ident = #ident::new();
                #schema_type::Index(&INDEX)
            };
            const SQL: &'static str = #sql;
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #name_scope;
        }

        impl<'a> drizzle::core::ToSQL<'a, #value<'a>> for #ident {
            fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                drizzle::core::SQL::raw(Self::ddl_sql())
            }
        }

        impl drizzle::core::SchemaItemTables for #ident {
            type Tables = drizzle::core::Nil;
        }
    }
}

/// `NAME_SCOPE` where index names are unique per schema, which is where the
/// table's own name is.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn name_scope_of_table(table: &Path, name: &str) -> TokenStream {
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
///
/// `keys` are the parts of the index without their order.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn unique_index_conflict_target(index: &Index, keys: &ConstSQL) -> TokenStream {
    let Index { ident, table, .. } = index;
    if !index.unique {
        return TokenStream::new();
    }
    quote! {
        impl drizzle::core::ConflictTarget<#table> for #ident {
            fn conflict_keys(&self) -> &'static str {
                #keys
            }

            fn conflict_where_clause(&self) -> ::core::option::Option<&'static str> {
                <Self as drizzle::core::DrizzleIndex>::WHERE_CLAUSE
            }
        }
    }
}
