//! Reads the select models from the rows of the MySQL drivers.

use proc_macro2::TokenStream;
use quote::quote;

use super::{Info, MySQL};
use crate::common::driver_row::DriverRow;
use crate::common::table::{Table, TableDialect};

/// Every driver's rows come in one wrapper.
pub fn driver_row() -> DriverRow {
    DriverRow {
        generics: quote! {
            <'__drizzle_row, __DrizzleRow: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
        },
        ty: quote!(drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>),
    }
}

pub fn row_impls(table: &Table<MySQL>) -> TokenStream {
    let row = driver_row();
    let select = table.model_ident("Select");
    let names = table.fields.iter().map(|field| &field.ident);
    let types: Vec<_> = table.fields.iter().map(|field| &field.field_type).collect();
    let values = table
        .fields
        .iter()
        .enumerate()
        .map(|(index, field)| read(field, &quote!(offset + #index)));
    let decoded = quote!(::core::result::Result::Ok(Self { #(#names: #values,)* }));
    let decode = row.decode_impls(&select, &types, &decoded, None);
    let null_probe = row.null_probe_impl(&select, types.len(), &quote!(row.is_null_at(column)?));
    quote!(#decode #null_probe)
}

fn read(field: &Info, index: &TokenStream) -> TokenStream {
    let Some(codec) = MySQL::codec(field) else {
        let ty = &field.field_type;
        return quote!(<#ty as drizzle::core::FromDrizzleRow<_>>::from_row_at(row, #index)?);
    };
    let mut value = quote!(row.decode_column::<#codec>(#index)?);
    if MySQL::is_json_payload(field) {
        value = quote!(#value.into_inner());
    }
    if !field.is_nullable {
        return value;
    }
    quote! {
        if row.is_null_at(#index)? {
            ::core::option::Option::None
        } else {
            ::core::option::Option::Some(#value)
        }
    }
}
