//! Decoding impls for the driver row types that generated models read.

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
    /// reads `row` from the column at `offset`; it may use `?`. `whole_row` is
    /// one for a row that holds nothing else, if it differs.
    pub fn decode_impls(
        &self,
        name: &Ident,
        columns: &[impl ToTokens],
        decoded: &TokenStream,
        whole_row: Option<&TokenStream>,
    ) -> TokenStream {
        let Self { generics, ty } = self;
        let column_count = columns.len();
        let columns = column_list(columns);
        let from_row = whole_row.map(|decoded| {
            quote! {
                fn from_row(row: &#ty) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    #decoded
                }
            }
        });
        quote! {
            impl #generics drizzle::core::FromDrizzleRow<#ty> for #name {
                const COLUMN_COUNT: usize = #column_count;

                fn from_row_at(row: &#ty, offset: usize) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    #decoded
                }

                #from_row
            }

            impl #generics drizzle::core::RowColumnList<#ty> for #name {
                type Columns = #columns;
            }
        }
    }

    /// Implements `NullProbeRow` for `name`, which reads `columns` columns.
    /// `is_null` tells whether the row's `column` is NULL; it may use `?`.
    ///
    /// An outer join without a match leaves every column NULL, and a match may
    /// have NULL in some, so the value is absent only if all of them are.
    #[cfg(any(feature = "postgres", feature = "mysql"))]
    pub fn null_probe_impl(
        &self,
        name: &Ident,
        columns: usize,
        is_null: &TokenStream,
    ) -> TokenStream {
        let Self { generics, ty } = self;
        if columns == 0 {
            return TokenStream::new();
        }
        quote! {
            impl #generics drizzle::core::NullProbeRow<#ty> for #name {
                fn is_null_at(
                    row: &#ty,
                    offset: usize,
                ) -> ::core::result::Result<bool, drizzle::error::DrizzleError> {
                    for column in offset..offset + #columns {
                        if !#is_null {
                            return ::core::result::Result::Ok(false);
                        }
                    }
                    ::core::result::Result::Ok(true)
                }
            }
        }
    }

    /// Implements `TryFrom<&Row>` for `name` with its `FromDrizzleRow`.
    pub fn try_from_impl(&self, name: &Ident) -> TokenStream {
        let Self { generics, ty } = self;
        quote! {
            impl #generics ::core::convert::TryFrom<&#ty> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(row: &#ty) -> ::core::result::Result<Self, Self::Error> {
                    <Self as drizzle::core::FromDrizzleRow<#ty>>::from_row(row)
                }
            }
        }
    }
}

/// The `Cons` list of `types`.
pub fn column_list(types: &[impl ToTokens]) -> TokenStream {
    types.iter().rev().fold(
        quote!(drizzle::core::Nil),
        |list, ty| quote!(drizzle::core::Cons<#ty, #list>),
    )
}
