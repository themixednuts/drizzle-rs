//! `#[derive(SQLiteSchema)]`, `#[derive(PostgresSchema)]` and
//! `#[derive(MySQLSchema)]`.

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::{Data, DeriveInput, Error, Fields, Result, Type};

use super::diagnostics::{duplicate_schema_fields, reject_schema_trait_derives, schema_name_check};
use super::table::{TableDialect, dialect};

/// What a dialect adds to the schema derive.
pub trait SchemaDialect: TableDialect {
    /// The migration snapshot of `entities`, an expression.
    fn snapshot(entities: &TokenStream) -> TokenStream;

    /// `Schema::create_statements`, for a dialect whose `CREATE` statements
    /// are not those of the first migration. The schema's items have `types`.
    fn create_statements(_types: &[&Type]) -> TokenStream {
        TokenStream::new()
    }
}

/// Expands the schema derive.
pub fn expand<D: SchemaDialect>(input: &DeriveInput) -> Result<TokenStream> {
    let derive = format!("{}Schema", D::PREFIX);
    reject_schema_trait_derives(input, &derive)?;
    let fields = fields(input, &derive)?;
    let (names, types): (Vec<_>, Vec<_>) = fields.iter().copied().unzip();

    let ident = &input.ident;
    let duplicates = duplicate_schema_fields(&fields);
    let name_check = schema_name_check::<D>(ident, &fields);
    let migrations = cfg!(feature = "std").then(|| migrations::<D>(ident, &types));
    // A repeated type is an error already; a second impl would add its own.
    let mut distinct = Vec::new();
    for ty in &types {
        if !distinct.contains(ty) {
            distinct.push(*ty);
        }
    }

    Ok(quote! {
        impl ::core::marker::Copy for #ident {}
        impl ::core::clone::Clone for #ident {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl ::core::fmt::Debug for #ident {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(::core::stringify!(#ident))
                    #(.field(::core::stringify!(#names), &self.#names))*
                    .finish()
            }
        }
        impl ::core::default::Default for #ident {
            fn default() -> Self {
                Self::new()
            }
        }
        // An empty schema has no items: the tuple is `()`.
        #[allow(clippy::unused_unit)]
        impl ::core::convert::From<#ident> for (#(#types,)*) {
            fn from(schema: #ident) -> Self {
                (#(schema.#names,)*)
            }
        }

        impl #ident {
            pub const fn new() -> Self {
                Self {
                    #(#names: <#types>::new(),)*
                }
            }

            /// The schema's items in the order of the fields.
            #[allow(clippy::unused_unit)]
            pub fn items(&self) -> (#(&#types,)*) {
                (#(&self.#names,)*)
            }
        }

        impl drizzle::core::SQLSchemaImpl for #ident {
            fn table_refs(&self) -> &'static [&'static drizzle::core::TableRef] {
                const ITEMS: &[::core::option::Option<&drizzle::core::TableRef>] =
                    &[#(<#types as drizzle::core::SchemaItemTables>::TABLE_REF_CONST),*];
                const TABLES: &[&drizzle::core::TableRef] =
                    &drizzle::core::schema_tables::<{ drizzle::core::count_schema_tables(ITEMS) }>(ITEMS);
                TABLES
            }
        }

        #migrations

        #(impl drizzle::core::SchemaHasTable<#distinct> for #ident {})*

        // The tables that foreign keys reference are in the schema too.
        const _: () = {
            const fn assert_schema_item<__Item: drizzle::core::ValidateSchemaItemForeignKeys<#ident>>() {}
            #(assert_schema_item::<#types>();)*
        };

        #duplicates
        #name_check
    })
}

/// The implementation of `drizzle::migrations::Schema`, which needs `std`.
fn migrations<D: SchemaDialect>(ident: &Ident, types: &[&Type]) -> TokenStream {
    let module = D::module();
    let schema_type = D::schema_type();
    let value = D::value_type();
    let dialect = dialect_variant::<D>();
    let snapshot = D::snapshot(&quote! {
        #module::schema::entities(&[
            #(<#types as drizzle::core::SQLSchema<'_, #schema_type, #value<'_>>>::TYPE,)*
        ])
    });
    let create_statements = D::create_statements(types);
    quote! {
        impl drizzle::migrations::Schema for #ident {
            fn dialect(&self) -> drizzle::Dialect {
                drizzle::Dialect::#dialect
            }

            fn to_snapshot(&self) -> drizzle::migrations::Snapshot {
                #snapshot
            }

            #create_statements
        }
    }
}

/// The variant of `Dialect`.
fn dialect_variant<D: TableDialect>() -> Ident {
    let name = format!("{:?}", dialect::<D>());
    Ident::new(&name, proc_macro2::Span::call_site())
}

fn fields<'a>(input: &'a DeriveInput, derive: &str) -> Result<Vec<(&'a Ident, &'a Type)>> {
    let Data::Struct(data) = &input.data else {
        return Err(Error::new_spanned(
            input,
            format!("#[derive({derive})] can only be applied to structs"),
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(Error::new_spanned(
            input,
            format!("#[derive({derive})] requires a struct with named fields"),
        ));
    };
    Ok(fields
        .named
        .iter()
        .filter_map(|field| Some((field.ident.as_ref()?, &field.ty)))
        .collect())
}
