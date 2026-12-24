//! Shared field assignment generation for postgres-sync and tokio-postgres `FromRow` derive.
//!
//! Both drivers share one row type. `ArrayString`, `ArrayVec` and UUID fields
//! convert through drizzle's `DrizzleRowByIndex` (and so `FromPostgresValue`).
//! Every other field decodes through `driver_types::FieldDecode`, which uses a
//! custom `DrizzlePostgresColumn` codec when the type has one and the
//! driver's `FromSql` otherwise. Every path returns a decode error instead of
//! panicking.

use super::ColumnAt;
use crate::common::is_option_type;
use crate::postgres::field::TypeCategory;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Field;

fn extract_inner_type(ty: &syn::Type) -> &syn::Type {
    if let syn::Type::Path(type_path) = ty
        && let Some(segment) = type_path.path.segments.last()
        && segment.ident == "Option"
        && let syn::PathArguments::AngleBracketed(args) = &segment.arguments
        && let Some(syn::GenericArgument::Type(inner_ty)) = args.args.first()
    {
        return inner_ty;
    }
    ty
}

/// The column index of `name`, or a `ConversionError` naming the column.
fn index_by_name(name: &str) -> TokenStream {
    let drizzle_error = crate::paths::core::drizzle_error();
    quote! {
        row.columns()
            .iter()
            .position(|column| column.name() == #name)
            .ok_or_else(|| #drizzle_error::ConversionError(
                ::std::format!("column '{}' not found", #name).into()
            ))?
    }
}

/// Decode `field`'s value from the column at `idx`, a `usize` expression.
fn value_at(idx: &TokenStream, field: &Field) -> TokenStream {
    let drizzle_error = crate::paths::core::drizzle_error();
    let ty = &field.ty;
    let category = TypeCategory::from_type(ty);

    // `[u8; N]` has no driver `FromSql`; its row impl reads the BYTEA and
    // checks the length.
    if category == TypeCategory::ByteArray {
        return quote! {
            <#ty as drizzle::core::FromDrizzleRow<drizzle::postgres::Row>>::from_row_at(row, #idx)?
        };
    }

    if matches!(
        category,
        TypeCategory::ArrayString | TypeCategory::ArrayVec | TypeCategory::Uuid
    ) {
        return quote! {{
            use drizzle::postgres::traits::DrizzleRowByIndex;
            DrizzleRowByIndex::get_column::<#ty>(row, #idx)?
        }};
    }

    let decode = |target: &syn::Type| {
        quote! {{
            use drizzle::postgres::driver_types::{FieldDecode, ViaColumn as _, ViaFromSql as _};
            (&&FieldDecode::<#target>::new()).decode_field(row, #idx)?
        }}
    };

    if is_option_type(ty) {
        // The probe accepts every wire type, so a custom codec only sees
        // non-NULL cells.
        let inner = decode(extract_inner_type(ty));
        quote! {
            if row
                .try_get::<_, ::std::option::Option<drizzle::core::AnyNullProbe>>(#idx)
                .map_err(|e| #drizzle_error::ConversionError(e.to_string().into()))?
                .is_none()
            {
                ::std::option::Option::None
            } else {
                ::std::option::Option::Some(#inner)
            }
        }
    } else {
        decode(ty)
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
    let value = value_at(&quote!(__drizzle_idx), field);
    quote!({ let __drizzle_idx: usize = #index; #value })
}
