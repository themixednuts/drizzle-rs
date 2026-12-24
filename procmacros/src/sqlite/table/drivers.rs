//! Decoding of table and view models from `SQLite` driver rows.
//!
//! Every driver decodes a field through `DrizzleRowByIndex::get_column`, which
//! dispatches the cell's storage class to the field type's `FromSQLiteValue`
//! codec. The drivers' own typed getters are not used: libsql's hit
//! `unreachable!` on a storage-class mismatch (NUMERIC affinity storing `10.0`
//! as INTEGER), and turso's `as_integer()`/`as_real()` accessors return `None`
//! for any other class, which a nullable field would read as NULL.

use super::MacroContext;
use crate::common::is_option_type;
use crate::paths::sqlite as sqlite_paths;
use crate::sqlite::field::FieldInfo;
use crate::sqlite::rows::driver_rows;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::Result;

const REFERENCE_TYPE_UNSUPPORTED: &str = "Reference types (&str, &[u8]) are not supported.\n\
     \n\
     Use owned types instead:\n\
     - &str -> String\n\
     - &[u8] -> Vec<u8>";

/// Implements row decoding for a table's or view's models, once per enabled
/// driver.
pub fn generate_row_impls(ctx: &MacroContext) -> Result<TokenStream> {
    let select_model = &ctx.select_model_ident;
    let fields = ctx
        .field_infos
        .iter()
        .enumerate()
        .map(|(index, info)| select_field(index, info))
        .collect::<Result<Vec<_>>>()?;
    let columns: Vec<_> = ctx
        .field_infos
        .iter()
        .map(FieldInfo::get_select_type)
        .collect();
    let value = quote!(::std::result::Result::Ok(Self { #(#fields)* }));
    let first_columns = quote!(drizzle::core::FromDrizzleRow::from_row_at(row, 0));

    let mut impls = TokenStream::new();
    for driver in driver_rows() {
        impls.extend(driver.row.try_from_impl(select_model, &first_columns));
        impls.extend(driver.row.decode_impls(select_model, &columns, &value));
    }

    if cfg!(feature = "rusqlite") {
        impls.extend(partial_model_impl(ctx));
    }
    Ok(impls)
}

/// `name: value,` for the select-model field at `offset + index`. `Option<T>`
/// maps only SQL NULL to `None`; a value that fails to decode is an error.
fn select_field(index: usize, info: &FieldInfo) -> Result<TokenStream> {
    let name = info.ident;
    if matches!(info.base_type, syn::Type::Reference(_)) {
        return Err(syn::Error::new_spanned(name, REFERENCE_TYPE_UNSUPPORTED));
    }
    let is_optional = syn::parse2::<syn::Type>(info.get_select_type())
        .map_or(info.is_nullable && !info.has_default, |ty| {
            is_option_type(&ty)
        });
    let value = decode_column(&quote!(offset + #index), info, is_optional);
    Ok(quote!(#name: #value,))
}

/// The field's value read from the column at `index`. JSON documents decode
/// through `Json<Payload>`'s codec.
fn decode_column(index: &TokenStream, info: &FieldInfo, is_optional: bool) -> TokenStream {
    let drizzle_row = sqlite_paths::drizzle_row();
    let base_type = info.base_type;
    let (ty, unwrap_json) = match (info.is_json_column(), is_optional) {
        (false, _) => (quote!(#base_type), quote!()),
        (true, false) => (
            quote!(drizzle::core::Json<#base_type>),
            quote!(.into_inner()),
        ),
        (true, true) => (
            quote!(drizzle::core::Json<#base_type>),
            quote!(.map(drizzle::core::Json::into_inner)),
        ),
    };
    let ty = if is_optional {
        quote!(::std::option::Option<#ty>)
    } else {
        ty
    };
    quote!(<_ as #drizzle_row>::get_column::<#ty>(row, #index)? #unwrap_json)
}

/// `TryFrom<&rusqlite::Row>` for the partial select model, whose fields are
/// all `Option<T>`. A column past the end of the row decodes as `None`.
fn partial_model_impl(ctx: &MacroContext) -> TokenStream {
    let partial_model = format_ident!("Partial{}", ctx.select_model_ident);
    let drizzle_error = crate::paths::core::drizzle_error();
    let fields = ctx.field_infos.iter().enumerate().map(|(index, info)| {
        let name = info.ident;
        let value = decode_column(&quote!(#index), info, true);
        quote! {
            #name: if #index < row.as_ref().column_count() { #value } else { None },
        }
    });
    quote! {
        impl ::std::convert::TryFrom<&drizzle::sqlite::rusqlite::Row<'_>> for #partial_model {
            type Error = #drizzle_error;

            fn try_from(row: &drizzle::sqlite::rusqlite::Row<'_>) -> ::std::result::Result<Self, Self::Error> {
                ::std::result::Result::Ok(Self { #(#fields)* })
            }
        }
    }
}
