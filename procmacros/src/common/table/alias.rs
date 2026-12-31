//! The type of `Users::alias::<U>()`, the table under another name.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::{Table, TableDialect};

/// Generates `UsersAlias<Tag>`, whose fields are the table's columns read from
/// the alias.
pub fn generate<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let vis = &table.vis;
    let alias = format_ident!("{}Alias", ident);
    let doc = format!(" [`{ident}`] under the name of `Tag`.");
    let names: Vec<_> = table.fields.iter().map(|field| &field.ident).collect();
    let columns: Vec<_> = table
        .fields
        .iter()
        .map(|field| table.column_type(field))
        .collect();
    let value = D::value_type();
    let schema_type = D::schema_type();
    let sql_table = quote!(drizzle::core::SQLTable<'a, #schema_type, #value<'a>>);
    let sql_schema = quote!(drizzle::core::SQLSchema<'a, #schema_type, #value<'a>>);
    let module = D::module();
    let table_trait = format_ident!("{}Table", D::PREFIX);
    let table_trait = quote!(#module::traits::#table_trait<'a>);
    let table_consts = D::table_consts(table);
    let table_consts = table_consts
        .iter()
        .map(|item| item.forwarded(&quote!(#ident), &table_trait));
    // A column of that name takes the place of the function, which
    // `SQLTable::alias` still offers.
    let constructor = table.unless_column(
        "alias",
        quote! {
            /// The table under the name of `Tag`, for joining it twice.
            pub const fn alias<__Tag: drizzle::core::Tag>() -> #alias<__Tag> {
                #alias::new()
            }
        },
    );

    quote! {
        #[doc = #doc]
        #vis struct #alias<__Tag: drizzle::core::Tag> {
            #(pub #names: #columns<drizzle::core::AliasKey<__Tag>>,)*
        }

        impl<__Tag: drizzle::core::Tag> #alias<__Tag> {
            pub const fn new() -> Self {
                Self {
                    #(#names: #columns::new(),)*
                }
            }
        }
        impl<__Tag: drizzle::core::Tag> ::core::marker::Copy for #alias<__Tag> {}
        impl<__Tag: drizzle::core::Tag> ::core::clone::Clone for #alias<__Tag> {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl<__Tag: drizzle::core::Tag> ::core::default::Default for #alias<__Tag> {
            fn default() -> Self {
                Self::new()
            }
        }
        impl<__Tag: drizzle::core::Tag> ::core::fmt::Debug for #alias<__Tag> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_tuple(::core::stringify!(#alias)).field(&__Tag::NAME).finish()
            }
        }
        impl #ident {
            #constructor
        }

        impl<__Tag: drizzle::core::Tag> drizzle::core::ScopeEntry for #alias<__Tag> {
            type Key = drizzle::core::AliasKey<__Tag>;
            type Nullable = drizzle::core::expr::NonNull;
            type Sources = ();
        }
        impl<__Tag: drizzle::core::Tag> drizzle::core::SQLTableInfo for #alias<__Tag> {
            fn name(&self) -> &'static str {
                __Tag::NAME
            }
            fn schema(&self) -> ::core::option::Option<&'static str> {
                <#ident as drizzle::core::DrizzleTable>::SCHEMA
            }
        }
        impl<'a, __Tag: drizzle::core::Tag> #sql_schema for #alias<__Tag> {
            const NAME: &'static str = <#ident as #sql_schema>::NAME;
            const TYPE: #schema_type = <#ident as #sql_schema>::TYPE;
            const SQL: &'static str = <#ident as #sql_schema>::SQL;
        }
        impl<'a, __Tag: drizzle::core::Tag> #sql_table for #alias<__Tag> {
            type Select = <#ident as #sql_table>::Select;
            type Insert<__State> = <#ident as #sql_table>::Insert<__State>;
            type Update = <#ident as #sql_table>::Update;
            type Aliased<__Name: drizzle::core::Tag> = #alias<__Name>;

            fn alias<__Name: drizzle::core::Tag>() -> Self::Aliased<__Name> {
                #alias::new()
            }
        }
        impl<'a, __Tag: drizzle::core::Tag> #table_trait for #alias<__Tag> {
            #(#table_consts)*
        }
        impl<'a, __Tag: drizzle::core::Tag> drizzle::core::ToSQL<'a, #value<'a>> for #alias<__Tag> {
            fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                drizzle::core::SQL::table(
                    const { &<#ident as drizzle::core::DrizzleTable>::TABLE_REF },
                ).alias(__Tag::NAME)
            }
        }
        impl<__Tag: drizzle::core::Tag> drizzle::core::HasSelectModel for #alias<__Tag> {
            type SelectModel = <#ident as drizzle::core::HasSelectModel>::SelectModel;
            const COLUMN_COUNT: usize = <#ident as drizzle::core::HasSelectModel>::COLUMN_COUNT;
        }
        impl<__Tag: drizzle::core::Tag> drizzle::core::IntoSelectTarget for #alias<__Tag> {
            type Marker = drizzle::core::SelectStar;
        }
    }
}
