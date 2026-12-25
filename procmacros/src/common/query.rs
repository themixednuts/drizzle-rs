//! What the relational query API needs from a table or view: its columns, its
//! [relations](super::relations), and impls that read its rows from JSON.

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

use super::relations;
use super::table::{FieldInfo, Table, TableDialect, option};

pub fn generate_query_api<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let vis = &table.vis;
    let select = table.model_ident("Select");
    let row = format_ident!("{}QueryRow", ident);
    let query_table = query_table_impl(table);
    let relations = relations::generate_relations(table);
    let decoder = json_decoder(table, false);
    let partial_decoder = json_decoder(table, true);
    let selector = column_selector(table);
    quote! {
        #query_table

        /// A row of a relational query that loads no relation.
        ///
        /// A row with relations is one of the `*With*` structs, such as
        /// `UsersWithPosts`.
        #[allow(dead_code)]
        #vis type #row = #select;

        #relations
        #decoder
        #partial_decoder
        #selector
    }
}

fn query_table_impl<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let name = &table.name;
    let schema = option(table.other_schema());
    let select = table.model_ident("Select");
    let partial_select = table.model_ident("PartialSelect");
    let selector = column_selector_ident(table);
    let columns = table.fields.iter().map(|field| &field.column_name);
    let tagged = table
        .fields
        .iter()
        .filter(|field| D::has_storage_tag(field))
        .map(|field| &field.column_name);
    let projections = table.fields.iter().filter_map(|field| {
        let column = &field.column_name;
        let kind = D::json_projection(field)?;
        Some(quote!(drizzle::core::query::JsonColumnProjection { column: #column, kind: #kind }))
    });
    quote! {
        impl drizzle::core::query::QueryTable for #ident {
            type Select = #select;
            type PartialSelect = #partial_select;
            type ColumnSelector = #selector;
            const TABLE_NAME: &'static str = #name;
            const TABLE_SCHEMA: ::core::option::Option<&'static str> = #schema;
            const COLUMN_NAMES: &'static [&'static str] = &[#(#columns),*];
            const BLOB_COLUMNS: &'static [&'static str] = &[#(#tagged),*];
            const JSON_PROJECTIONS: &'static [drizzle::core::query::JsonColumnProjection] =
                &[#(#projections),*];
        }
    }
}

/// Implements `Deserialize` for a select model, or for the partial one, whose
/// fields are all optional.
fn json_decoder<D: TableDialect>(table: &Table<D>, is_partial: bool) -> TokenStream {
    let model = table.model_ident(if is_partial {
        "PartialSelect"
    } else {
        "Select"
    });
    let state = format_ident!("__{}JsonState", model);
    let names: Vec<_> = table.fields.iter().map(|field| &field.ident).collect();
    let columns: Vec<_> = table
        .fields
        .iter()
        .map(|field| &field.column_name)
        .collect();
    let is_optional = |field: &FieldInfo<D>| is_partial || field.is_nullable;
    let types: Vec<_> = table
        .fields
        .iter()
        .map(|field| {
            let ty = &field.base_type;
            if is_optional(field) {
                quote!(::core::option::Option<#ty>)
            } else {
                quote!(#ty)
            }
        })
        .collect();
    let values = table.fields.iter().zip(&types).map(|(field, ty)| {
        let column = &field.column_name;
        match D::json_decoder(field) {
            None => quote!(map.next_value::<#ty>()?),
            Some(decode) if is_optional(field) => {
                quote!(drizzle::core::query::decode_nullable_column(map, #column, #decode)?)
            }
            Some(decode) => {
                quote!(drizzle::core::query::decode_column(map, #column, #decode)?)
            }
        }
    });
    let finished = table.fields.iter().map(|field| {
        let name = &field.ident;
        let column = &field.column_name;
        if is_optional(field) {
            quote!(state.#name.flatten())
        } else {
            quote! {
                state.#name.ok_or_else(|| {
                    <__E as drizzle::core::serde::de::Error>::missing_field(#column)
                })?
            }
        }
    });

    quote! {
        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        pub struct #state {
            #(#names: ::core::option::Option<#types>,)*
        }

        impl<'de> drizzle::core::query::JsonObjectDecoder<'de> for #model {
            type State = #state;

            fn begin() -> Self::State {
                #state { #(#names: ::core::option::Option::None,)* }
            }

            fn decode_field<__A>(
                state: &mut Self::State,
                key: &str,
                map: &mut __A,
            ) -> ::core::result::Result<bool, __A::Error>
            where
                __A: drizzle::core::serde::de::MapAccess<'de>,
            {
                match key {
                    #(#columns => state.#names = ::core::option::Option::Some(#values),)*
                    _ => return ::core::result::Result::Ok(false),
                }
                ::core::result::Result::Ok(true)
            }

            fn finish<__E>(state: Self::State) -> ::core::result::Result<Self, __E>
            where
                __E: drizzle::core::serde::de::Error,
            {
                ::core::result::Result::Ok(Self { #(#names: #finished,)* })
            }
        }

        impl<'de> drizzle::core::serde::Deserialize<'de> for #model {
            fn deserialize<__D>(deserializer: __D) -> ::core::result::Result<Self, __D::Error>
            where
                __D: drizzle::core::serde::Deserializer<'de>,
            {
                drizzle::core::query::deserialize_row(deserializer)
            }
        }
    }
}

fn column_selector_ident<D: TableDialect>(table: &Table<D>) -> Ident {
    format_ident!("{}ColumnSelector", table.ident)
}

/// The argument of `.columns(...)`, with a method for each column.
fn column_selector<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let vis = &table.vis;
    let selector = column_selector_ident(table);
    let names = table.fields.iter().map(|field| &field.ident);
    let columns = table.fields.iter().map(|field| &field.column_name);
    // A column of that name takes the place of the function, which
    // `QueryTable::columns` still offers.
    let function = table.unless_column(
        "columns",
        quote! {
            /// Chooses the columns that a relational query loads.
            #vis fn columns(&self) -> #selector {
                ::core::default::Default::default()
            }
        },
    );
    quote! {
        #[doc(hidden)]
        #[derive(Default)]
        #vis struct #selector {
            selected: drizzle::core::alloc::vec::Vec<&'static str>,
        }

        impl #selector {
            #(
                pub fn #names(mut self) -> Self {
                    self.selected.push(#columns);
                    self
                }
            )*
        }

        impl drizzle::core::query::IntoColumnSelection for #selector {
            fn into_column_names(self) -> drizzle::core::alloc::vec::Vec<&'static str> {
                self.selected
            }
        }

        impl #ident {
            #function
        }
    }
}
