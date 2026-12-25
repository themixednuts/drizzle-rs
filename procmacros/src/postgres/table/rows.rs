//! Reads the select models from the rows of the PostgreSQL drivers.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse_quote;

use super::{Info, Postgres};
use crate::common::driver_row::DriverRow;
use crate::common::table::{Table, TableDialect};
use crate::postgres::rows::{self, data_api_row, native_row};

pub fn row_impls(table: &Table<Postgres>) -> TokenStream {
    let native = native_row().map(|row| {
        // The macro knows more than the type tells.
        let read = |field: &Info, index: &TokenStream, is_optional| {
            if Postgres::is_json_payload(field) {
                return read_json(field, index, is_optional);
            }
            let ty = &field.base_type;
            if Postgres::codec(field).is_some() {
                let codec = Postgres::column_codec();
                let decode = quote!(<#ty as #codec>::decode);
                return if is_optional {
                    quote!(drizzle::postgres::driver_types::read_nullable(row, #index, #decode)?)
                } else {
                    quote!(#decode(row, #index)?)
                };
            }
            if is_optional {
                rows::read(&parse_quote!(::core::option::Option<#ty>), index)
            } else {
                rows::read(ty, index)
            }
        };
        let is_null = quote!(drizzle::postgres::driver_types::is_null(row, column)?);
        driver_impls(table, &row, read, &is_null)
    });
    let data_api = data_api_row().map(|row| {
        let read = |field: &Info, index: &TokenStream, is_optional| {
            if Postgres::is_json_payload(field) {
                return read_json(field, index, is_optional);
            }
            let ty = &field.base_type;
            if is_optional {
                rows::read_as(&quote!(::core::option::Option<#ty>), index)
            } else {
                rows::read_as(&quote!(#ty), index)
            }
        };
        let is_null = quote!(drizzle::postgres::aws_data_api::is_null_at(row, column)?);
        driver_impls(table, &row, read, &is_null)
    });
    quote!(#native #data_api)
}

/// `read` returns the value of a field in the row's column at an index. Only
/// NULL reads as `None`; a value of another type is an error.
fn driver_impls(
    table: &Table<Postgres>,
    row: &DriverRow,
    read: impl Fn(&Info, &TokenStream, bool) -> TokenStream,
    is_null: &TokenStream,
) -> TokenStream {
    let select = table.model_ident("Select");
    let partial = table.model_ident("PartialSelect");
    let names: Vec<_> = table.fields.iter().map(|field| &field.ident).collect();
    let types: Vec<_> = table.fields.iter().map(|field| &field.field_type).collect();
    let values = table
        .fields
        .iter()
        .enumerate()
        .map(|(index, field)| read(field, &quote!(offset + #index), field.is_nullable));
    let decoded = quote!(::core::result::Result::Ok(Self { #(#names: #values,)* }));
    // A column past the end of the row is not selected.
    let partial_values = table.fields.iter().enumerate().map(|(index, field)| {
        let value = read(field, &quote!(#index), true);
        quote!(if #index < row.len() { #value } else { ::core::option::Option::None })
    });

    let decode = row.decode_impls(&select, &types, &decoded);
    let try_from = row.try_from_impl(
        &select,
        &quote!(drizzle::core::FromDrizzleRow::from_row_at(row, 0)),
    );
    let partial = row.try_from_impl(
        &partial,
        &quote!(::core::result::Result::Ok(Self { #(#names: #partial_values,)* })),
    );
    let null_probe = row.null_probe_impl(&select, types.len(), is_null);
    quote! {
        #decode
        #try_from
        #partial
        #null_probe
    }
}

fn read_json(field: &Info, index: &TokenStream, is_optional: bool) -> TokenStream {
    let ty = &field.base_type;
    let json = quote!(drizzle::core::Json<#ty>);
    if is_optional {
        let value = rows::read_as(&quote!(::core::option::Option<#json>), index);
        quote!(#value.map(drizzle::core::Json::into_inner))
    } else {
        let value = rows::read_as(&json, index);
        quote!(#value.into_inner())
    }
}
