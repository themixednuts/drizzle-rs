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

    let mut impls = TokenStream::new();
    for driver in driver_rows() {
        impls.extend(driver.row.try_from_impl(&select));
        impls.extend(driver.row.decode_impls(&select, &types, &value, None));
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
