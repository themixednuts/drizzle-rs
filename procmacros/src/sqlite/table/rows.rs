//! Reads the select models from the rows of the SQLite drivers.
//!
//! Every driver reads a field through `DrizzleRowByIndex::get_column`, which
//! converts the cell by its storage class. The drivers' own typed getters are
//! not used: libsql's hit `unreachable!` on another storage class (NUMERIC
//! affinity stores `10.0` as INTEGER), and turso's return `None` for it,
//! which a nullable field would read as NULL.

use proc_macro2::TokenStream;
use quote::quote;

use super::{Info, SQLite};
use crate::common::table::{Table, TableDialect};
use crate::sqlite::rows::driver_rows;

pub fn row_impls(table: &Table<SQLite>) -> TokenStream {
    let select = table.model_ident("Select");
    let names = table.fields.iter().map(|field| &field.ident);
    let values = table
        .fields
        .iter()
        .enumerate()
        .map(|(index, field)| read(field, &quote!(offset + #index), field.is_nullable));
    let types: Vec<_> = table.fields.iter().map(|field| &field.field_type).collect();
    let value = quote!(::core::result::Result::Ok(Self { #(#names: #values,)* }));
    let first_columns = quote!(drizzle::core::FromDrizzleRow::from_row_at(row, 0));

    let mut impls = TokenStream::new();
    for driver in driver_rows() {
        impls.extend(driver.row.try_from_impl(&select, &first_columns));
        impls.extend(driver.row.decode_impls(&select, &types, &value));
    }
    if cfg!(feature = "rusqlite") {
        impls.extend(partial_model_impl(table));
    }
    impls
}

/// The value of `field` in the row's column `index`. Only NULL reads as
/// `None`; a value of another type is an error.
fn read(field: &Info, index: &TokenStream, is_optional: bool) -> TokenStream {
    let ty = &field.base_type;
    let is_json = SQLite::is_json(field);
    let mut ty = quote!(#ty);
    if is_json {
        ty = quote!(drizzle::core::Json<#ty>);
    }
    if is_optional {
        ty = quote!(::core::option::Option<#ty>);
    }
    let payload = match (is_json, is_optional) {
        (false, _) => TokenStream::new(),
        (true, false) => quote!(.into_inner()),
        (true, true) => quote!(.map(drizzle::core::Json::into_inner)),
    };
    quote!(<_ as drizzle::sqlite::traits::DrizzleRowByIndex>::get_column::<#ty>(row, #index)? #payload)
}

/// Reads the partial select model, whose fields are all optional, from a
/// rusqlite row. A column past the end of the row is `None`.
fn partial_model_impl(table: &Table<SQLite>) -> TokenStream {
    let partial = table.model_ident("PartialSelect");
    let names = table.fields.iter().map(|field| &field.ident);
    let values = table.fields.iter().enumerate().map(|(index, field)| {
        let value = read(field, &quote!(#index), true);
        quote!(if #index < row.as_ref().column_count() { #value } else { None })
    });
    quote! {
        impl ::core::convert::TryFrom<&drizzle::sqlite::rusqlite::Row<'_>> for #partial {
            type Error = drizzle::error::DrizzleError;

            fn try_from(
                row: &drizzle::sqlite::rusqlite::Row<'_>,
            ) -> ::core::result::Result<Self, Self::Error> {
                ::core::result::Result::Ok(Self { #(#names: #values,)* })
            }
        }
    }
}
