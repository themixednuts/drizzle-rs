//! Dialect-agnostic code generation traits and utilities.
//!
//! This module provides traits that abstract over the differences between
//! `SQLite`, `PostgreSQL`, and `MySQL` code generation, allowing shared generator
//! functions to work with each dialect.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::Ident;

use crate::paths::core as core_paths;

/// Provides dialect-specific type paths for code generation.
///
/// This trait is implemented by each supported SQL dialect to provide
/// the appropriate fully-qualified paths for their respective types.
pub trait GeneratorPaths {
    /// Returns the path to the dialect's value type (e.g., `SQLiteValue`, `PostgresValue`)
    fn value_type() -> TokenStream;

    /// Returns the path to the dialect's schema type (e.g., `SQLiteSchemaType`, `PostgresSchemaType`)
    fn schema_type() -> TokenStream;
}

/// Type alias for dialect selection
pub trait Dialect: GeneratorPaths {}

// =============================================================================
// SQLite Dialect Implementation
// =============================================================================

#[cfg(feature = "sqlite")]
mod sqlite_impl {
    use super::{Dialect, GeneratorPaths, TokenStream};

    /// Marker struct for `SQLite` dialect
    pub struct SqliteDialect;

    impl GeneratorPaths for SqliteDialect {
        fn value_type() -> TokenStream {
            crate::paths::sqlite::sqlite_value()
        }

        fn schema_type() -> TokenStream {
            crate::paths::sqlite::sqlite_schema_type()
        }
    }

    impl Dialect for SqliteDialect {}
}

#[cfg(feature = "sqlite")]
pub use sqlite_impl::SqliteDialect;

// =============================================================================
// PostgreSQL Dialect Implementation
// =============================================================================

#[cfg(feature = "postgres")]
mod postgres_impl {
    use super::{Dialect, GeneratorPaths, TokenStream};

    /// Marker struct for `PostgreSQL` dialect
    pub struct PostgresDialect;

    impl GeneratorPaths for PostgresDialect {
        fn value_type() -> TokenStream {
            crate::paths::postgres::postgres_value()
        }

        fn schema_type() -> TokenStream {
            crate::paths::postgres::postgres_schema_type()
        }
    }

    impl Dialect for PostgresDialect {}
}

#[cfg(feature = "postgres")]
pub use postgres_impl::PostgresDialect;

// =============================================================================
// MySQL Dialect Implementation
// =============================================================================

#[cfg(feature = "mysql")]
mod mysql_impl {
    use super::{Dialect, GeneratorPaths, TokenStream};

    /// Marker struct for `MySQL` code generation.
    pub struct MySQLDialect;

    impl GeneratorPaths for MySQLDialect {
        fn value_type() -> TokenStream {
            crate::paths::mysql::mysql_value()
        }

        fn schema_type() -> TokenStream {
            crate::paths::mysql::mysql_schema_type()
        }
    }

    impl Dialect for MySQLDialect {}
}

#[cfg(feature = "mysql")]
pub use mysql_impl::MySQLDialect;

/// Generate `ToSQL` trait implementation for a given dialect.
///
/// This is a dialect-agnostic version that works with every supported SQL dialect.
pub fn generate_to_sql<D: Dialect>(
    struct_ident: &impl ToTokens,
    body: &TokenStream,
) -> TokenStream {
    let to_sql = core_paths::to_sql();
    let sql = core_paths::sql();
    let value_type = D::value_type();

    quote! {
        impl<'a> #to_sql<'a, #value_type<'a>> for #struct_ident {
            fn to_sql(&self) -> #sql<'a, #value_type<'a>> {
                #body
            }
        }
    }
}

/// Generate `SQLColumn` trait implementation for a given dialect.
#[allow(clippy::too_many_arguments)]
pub fn generate_sql_column<D: Dialect>(
    struct_ident: &impl ToTokens,
    table: &TokenStream,
    table_type: &TokenStream,
    foreign_keys: &TokenStream,
    r#type: &TokenStream,
    primary_key: &TokenStream,
    not_null: &TokenStream,
    unique: &TokenStream,
    default: &TokenStream,
    default_fn: &TokenStream,
) -> TokenStream {
    let sql_column = core_paths::sql_column();
    let value_type = D::value_type();

    quote! {
        impl<'a> #sql_column<'a, #value_type<'a>> for #struct_ident {
            type Table = #table;
            type TableType = #table_type;
            type ForeignKeys = #foreign_keys;
            type Type = #r#type;

            const PRIMARY_KEY: bool = #primary_key;
            const NOT_NULL: bool = #not_null;
            const UNIQUE: bool = #unique;
            const DEFAULT: ::std::option::Option<Self::Type> = #default;

            fn default_fn(&'a self) -> ::std::option::Option<impl Fn() -> Self::Type> {
                #default_fn
            }
        }
    }
}

/// Configuration for generating an `SQLTable` trait implementation.
pub struct SQLTableConfig<'a> {
    pub struct_ident: &'a Ident,
    pub select: TokenStream,
    pub insert: TokenStream,
    pub update: TokenStream,
    pub aliased: TokenStream,
    pub foreign_keys: TokenStream,
    pub primary_key: TokenStream,
    pub constraints: TokenStream,
}

/// Generate `SQLTable` trait implementation for a given dialect.
pub fn generate_sql_table<D: Dialect>(config: SQLTableConfig<'_>) -> TokenStream {
    let tag = core_paths::tag();
    let sql_table = core_paths::sql_table();
    let sql_table_meta = core_paths::sql_table_meta();
    let schema_type = D::schema_type();
    let value_type = D::value_type();

    let SQLTableConfig {
        struct_ident,
        select,
        insert,
        update,
        aliased,
        foreign_keys,
        primary_key,
        constraints,
    } = config;

    quote! {
        impl<'a> #sql_table<'a, #schema_type, #value_type<'a>> for #struct_ident {
            type Select = #select;
            type Insert<T> = #insert;
            type Update = #update;
            type Aliased<Name: #tag + 'static> = #aliased<Name>;
            type ForeignKeys = #foreign_keys;
            type PrimaryKey = #primary_key;
            type Constraints = #constraints;

            fn alias<Name: #tag + 'static>() -> Self::Aliased<Name> {
                #aliased::<Name>::new()
            }
        }

        impl #sql_table_meta for #struct_ident {
            type ForeignKeys = #foreign_keys;
            type PrimaryKey = #primary_key;
            type Constraints = #constraints;
        }
    }
}

/// Generate `SQLSchema` trait implementation for a given dialect.
///
/// `name_scope` is the item's `NAME_SCOPE`; `None` keeps the default, for
/// items that claim no name in a schema, such as aliases.
pub fn generate_sql_schema<D: Dialect>(
    struct_ident: &impl ToTokens,
    name: &TokenStream,
    r#type: &TokenStream,
    const_sql: &TokenStream,
    name_scope: Option<&TokenStream>,
) -> TokenStream {
    let sql_schema = core_paths::sql_schema();
    let schema_type = D::schema_type();
    let value_type = D::value_type();
    let name_scope = name_scope.map(|scope| {
        quote! {
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #scope;
        }
    });

    quote! {
        impl<'a> #sql_schema<'a, #schema_type, #value_type<'a>> for #struct_ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type = #r#type;
            const SQL: &'static str = #const_sql;
            #name_scope
        }
    }
}

/// The `NAME_SCOPE` of a table or view: its schema (empty when it has none)
/// and its name, from its `TABLE_REF`. Tables and views share that scope.
pub fn table_name_scope(struct_ident: &impl ToTokens) -> TokenStream {
    quote! {
        {
            const TABLE: &drizzle::core::TableRef =
                &<#struct_ident as drizzle::core::DrizzleTable>::TABLE_REF;
            ::core::option::Option::Some((
                match TABLE.schema {
                    ::core::option::Option::Some(schema) => schema,
                    ::core::option::Option::None => "",
                },
                TABLE.name,
            ))
        }
    }
}

/// Generate `SQLSchema` for fields trait implementation for a given dialect.
pub fn generate_sql_schema_field<D: Dialect>(
    struct_ident: &impl ToTokens,
    name: &TokenStream,
    r#type: &TokenStream,
    sql: &TokenStream,
) -> TokenStream {
    let sql_schema = core_paths::sql_schema();
    let value_type = D::value_type();

    quote! {
        impl<'a> #sql_schema<'a, &'a str, #value_type<'a>> for #struct_ident {
            const NAME: &'static str = #name;
            const TYPE: &'a str = #r#type;
            const SQL: &'static str = #sql;
        }
    }
}

/// Implements `Debug`, `Clone`, `PartialEq` and `Default` for a generated
/// model struct, bounded on its field types instead of required of them.
///
/// `#[derive(..)]` on a struct with concrete field types demands every trait
/// of every field where the struct is defined, so a model with a JSON payload
/// or a custom column type forced those traits onto user types (and each
/// dialect worked around it differently). Here each impl carries
/// `where for<'__drizzle> FieldTy: Trait` bounds. The higher-ranked form keeps
/// rustc from checking the bounds at the definition, so the model gets a
/// trait exactly when all of its field types implement it, and nothing is
/// required of user types.
pub fn model_std_impls(ident: &Ident, fields: &[(&Ident, TokenStream)]) -> TokenStream {
    let names: Vec<&Ident> = fields.iter().map(|(name, _)| *name).collect();
    let types: Vec<&TokenStream> = fields.iter().map(|(_, ty)| ty).collect();

    quote! {
        #[automatically_derived]
        impl ::core::fmt::Debug for #ident
        where
            #(for<'__drizzle> #types: ::core::fmt::Debug,)*
        {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(::core::stringify!(#ident))
                    #(.field(::core::stringify!(#names), &self.#names))*
                    .finish()
            }
        }

        #[automatically_derived]
        impl ::core::clone::Clone for #ident
        where
            #(for<'__drizzle> #types: ::core::clone::Clone,)*
        {
            fn clone(&self) -> Self {
                Self {
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                }
            }
        }

        #[automatically_derived]
        impl ::core::cmp::PartialEq for #ident
        where
            #(for<'__drizzle> #types: ::core::cmp::PartialEq,)*
        {
            fn eq(&self, other: &Self) -> bool {
                true #(&& self.#names == other.#names)*
            }
        }

        #[automatically_derived]
        impl ::core::default::Default for #ident
        where
            #(for<'__drizzle> #types: ::core::default::Default,)*
        {
            fn default() -> Self {
                Self {
                    #(#names: ::core::default::Default::default(),)*
                }
            }
        }
    }
}

/// Names the markers an attribute was written with (`#[column(PRIMARY)]`) in a
/// hidden const, so an editor can resolve them and show their documentation.
/// The const is `_{prefix}ATTR_MARKERS_{item}`.
pub fn attr_markers(
    prefix: &str,
    item: &impl quote::IdentFragment,
    markers: &[syn::ExprPath],
) -> TokenStream {
    if markers.is_empty() {
        return TokenStream::new();
    }
    let name = quote::format_ident!("_{}ATTR_MARKERS_{}", prefix, item);
    quote! {
        #[doc(hidden)]
        #[allow(dead_code, non_upper_case_globals)]
        const #name: () = {
            #( let _ = #markers; )*
        };
    }
}

/// The body of a JSON payload column's `default_fn()`. The function in
/// `DEFAULT_FN` returns the declared type, the payload or an `Option` of it;
/// the column's value is `Json(payload)`.
pub fn json_default_fn(default_fn: &impl ToTokens, nullable: bool) -> TokenStream {
    if nullable {
        quote! {
            ::core::option::Option::Some(|| {
                ::core::option::Option::map((#default_fn)(), drizzle::core::Json)
            })
        }
    } else {
        quote!(::core::option::Option::Some(|| drizzle::core::Json((#default_fn)())))
    }
}
