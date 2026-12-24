//! Decoding impls for the driver row types that generated models read.

use crate::paths::core as core_paths;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::Ident;

/// A driver's row type, with the generics an impl for it declares.
pub struct DriverRow {
    pub generics: TokenStream,
    pub ty: TokenStream,
}

impl DriverRow {
    /// Implements `FromDrizzleRow` and `RowColumnList` for `name`, which reads
    /// `columns` from the row.
    ///
    /// `decoded` is an expression of type `Result<Self, DrizzleError>` that
    /// reads `row` from the column at `offset`; it may use `?`.
    pub fn decode_impls(
        &self,
        name: &Ident,
        columns: &[impl ToTokens],
        decoded: &TokenStream,
    ) -> TokenStream {
        let Self { generics, ty } = self;
        let drizzle_error = core_paths::drizzle_error();
        let row_column_list = core_paths::row_column_list();
        let column_count = columns.len();
        let columns = column_list(columns);
        quote! {
            impl #generics drizzle::core::FromDrizzleRow<#ty> for #name {
                const COLUMN_COUNT: usize = #column_count;

                fn from_row_at(row: &#ty, offset: usize) -> ::std::result::Result<Self, #drizzle_error> {
                    #decoded
                }
            }

            impl #generics #row_column_list<#ty> for #name {
                type Columns = #columns;
            }
        }
    }

    /// Implements `TryFrom<&Row>` for `name`. `decoded` is an expression of type
    /// `Result<Self, DrizzleError>` that reads `row`; it may use `?`.
    pub fn try_from_impl(&self, name: &Ident, decoded: &TokenStream) -> TokenStream {
        let Self { generics, ty } = self;
        let drizzle_error = core_paths::drizzle_error();
        quote! {
            impl #generics ::std::convert::TryFrom<&#ty> for #name {
                type Error = #drizzle_error;

                fn try_from(row: &#ty) -> ::std::result::Result<Self, Self::Error> {
                    #decoded
                }
            }
        }
    }
}

/// The `Cons` list of `types`.
pub fn column_list(types: &[impl ToTokens]) -> TokenStream {
    let type_set_nil = core_paths::type_set_nil();
    let type_set_cons = core_paths::type_set_cons();
    types.iter().rev().fold(
        quote!(#type_set_nil),
        |list, ty| quote!(#type_set_cons<#ty, #list>),
    )
}
