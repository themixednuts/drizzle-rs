//! Row decoding for `SQLiteFromRow`.

use super::ColumnAt;
use crate::paths::sqlite as sqlite_paths;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Field;

/// The field's value, through Drizzle's `FromSQLiteValue` codec.
pub fn field_value(at: &ColumnAt, field: &Field) -> TokenStream {
    let ty = &field.ty;
    let by_index = |index: &TokenStream| {
        let row = sqlite_paths::drizzle_row();
        quote!(<_ as #row>::get_column::<#ty>(row, #index)?)
    };
    let by_name = |name: &str| {
        let row = sqlite_paths::drizzle_row_by_name();
        quote!(<_ as #row>::get_column_by_name::<#ty>(row, #name)?)
    };
    match at {
        ColumnAt::Index(index) => by_index(index),
        ColumnAt::Name(name) => by_name(name),
        ColumnAt::NameAtStart { name, nested } => {
            let (by_name, by_index) = (by_name(name), by_index(nested));
            quote!(if offset == 0 { #by_name } else { #by_index })
        }
    }
}
