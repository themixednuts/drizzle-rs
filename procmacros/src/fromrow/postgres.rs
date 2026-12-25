//! Field values for `#[derive(PostgresFromRow)]`, from the row type that
//! postgres and tokio-postgres share.

use super::ColumnAt;
use crate::postgres::rows;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Field;

/// The column index of `name`, or a `ConversionError` naming the column.
fn index_by_name(name: &str) -> TokenStream {
    quote! {
        row.columns()
            .iter()
            .position(|column| column.name() == #name)
            .ok_or_else(|| drizzle::error::DrizzleError::ConversionError(
                drizzle::core::alloc::format!("column '{}' not found", #name).into()
            ))?
    }
}

/// The field's value, decoded from the row.
pub fn field_value(at: &ColumnAt, field: &Field) -> TokenStream {
    let index = match at {
        ColumnAt::Index(index) => index.clone(),
        ColumnAt::Name(name) => index_by_name(name),
        ColumnAt::NameAtStart { name, nested } => {
            let by_name = index_by_name(name);
            quote!(if offset == 0 { #by_name } else { #nested })
        }
    };
    let value = rows::read(&field.ty, &quote!(__drizzle_idx));
    quote!({ let __drizzle_idx: usize = #index; #value })
}
