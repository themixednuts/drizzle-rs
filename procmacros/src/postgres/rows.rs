//! The row types of the PostgreSQL drivers that are enabled, and how a field
//! is read from them.

use drizzle_migrations::attributes::{RustType, option_inner, vec_inner};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::common::driver_row::DriverRow;
use crate::common::types::rust_type;

/// The row type that postgres and tokio-postgres share.
pub fn native_row() -> Option<DriverRow> {
    cfg!(any(feature = "postgres-sync", feature = "tokio-postgres")).then(|| DriverRow {
        generics: TokenStream::new(),
        ty: quote!(drizzle::postgres::Row),
    })
}

/// The row type of the AWS Data API.
pub fn data_api_row() -> Option<DriverRow> {
    cfg!(feature = "aws-data-api").then(|| DriverRow {
        generics: TokenStream::new(),
        ty: quote!(drizzle::postgres::aws_data_api::Row),
    })
}

/// Reads a `ty` from the column at `index` of a native row.
///
/// The macro cannot see whether a type of another name has a codec or is one
/// the driver reads, so method resolution picks the way.
pub fn read(ty: &Type, index: &TokenStream) -> TokenStream {
    // The driver has no `FromSql` for these, or a narrower one: its `String`
    // reads no enum, and its `IpAddr` drops the netmask.
    let reads_itself = |ty: &Type| {
        matches!(
            rust_type(ty),
            RustType::ByteArray | RustType::String | RustType::Duration | RustType::IpAddr
        )
    };
    let elements = vec_inner(option_inner(ty).unwrap_or(ty));
    if reads_itself(ty) || elements.is_some_and(reads_itself) {
        return read_as(&quote!(#ty), index);
    }
    match rust_type(ty) {
        // These convert from text and bytes of any column type.
        RustType::ArrayString
        | RustType::ArrayVec
        | RustType::Bytes
        | RustType::CompactString
        | RustType::SmallVec
        | RustType::Uuid => quote! {
            drizzle::postgres::traits::DrizzleRowByIndex::get_column::<#ty>(row, #index)?
        },
        _ => {
            let decode = |ty: &Type| {
                quote! {
                    (&&drizzle::postgres::driver_types::FieldDecode::<#ty>::new())
                        .decode_field(row, index)
                }
            };
            let read = match option_inner(ty) {
                // A codec only sees values that are not NULL.
                Some(inner) => {
                    let decode = decode(inner);
                    quote! {
                        drizzle::postgres::driver_types::read_nullable(row, #index, |row, index| #decode)?
                    }
                }
                None => {
                    let decode = decode(ty);
                    quote!({ let index: usize = #index; #decode? })
                }
            };
            quote! {{
                use drizzle::postgres::driver_types::{ViaColumn as _, ViaFromSQL as _};
                #read
            }}
        }
    }
}

/// Reads a `ty` through its `FromDrizzleRow` impl, on any driver.
pub fn read_as(ty: &TokenStream, index: &TokenStream) -> TokenStream {
    quote!(<#ty as drizzle::core::FromDrizzleRow<_>>::from_row_at(row, #index)?)
}
