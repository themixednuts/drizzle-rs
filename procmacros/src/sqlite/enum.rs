use crate::common::enum_utils::{
    has_explicit_discriminants, has_integer_repr, resolve_discriminants, validate_marker_attribute,
};
use crate::sqlite::rows::driver_rows;
use drizzle_migrations::attributes::variant_label;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{Attribute, DataEnum, Ident};

// Generate implementation for text-based enum representation
pub fn generate_enum_impl(
    name: &Ident,
    data: &DataEnum,
    attrs: &[Attribute],
) -> syn::Result<TokenStream> {
    let type_name = name.unraw().to_string();

    // `#[sqlite_enum]` marks an enum that also derives `PostgresEnum` or
    // `MySQLEnum`; those then leave the dialect-neutral impls to this derive.
    validate_marker_attribute(attrs, "sqlite_enum")?;

    let display_variants = data.variants.iter().map(|variant| {
        let variant_name = &variant.ident;
        let variant_str = variant_label(variant_name);

        quote! {
            #name::#variant_name => write!(f, #variant_str),
        }
    });

    let to_str_variants: Vec<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;
            let label = variant_label(ident);

            quote! {
                #name::#ident => #label
            }
        })
        .collect();

    let to_str_ref_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;
            let label = variant_label(ident);

            quote! {
                &#name::#ident => #label
            }
        })
        .collect();

    let from_str_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;
            let label = variant_label(ident);

            quote! {
                #label => #name::#ident,
            }
        })
        .collect();

    // Resolve discriminants with uniqueness validation
    let resolved = resolve_discriminants(data)?;

    let to_integer_variants: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            quote! { #name::#ident => #value }
        })
        .collect();

    let to_integer_ref_variants: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            quote! { &#name::#ident => #value }
        })
        .collect();

    let from_integer_variants: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            quote! { i if i == #value => #name::#ident }
        })
        .collect();

    // Detect storage format: INTEGER if has explicit discriminants or #[repr(iN)]
    let is_integer_storage = has_explicit_discriminants(data) || has_integer_repr(attrs);
    let enum_sql_type = if is_integer_storage {
        quote! { drizzle::sqlite::types::Integer }
    } else {
        quote! { drizzle::sqlite::types::Text }
    };

    let base_impls = quote! {

        impl ::core::convert::From<#name> for i64 {
            fn from(value: #name) -> Self {
                match value {
                    #(#to_integer_variants,)*
                }
            }
        }

        impl ::core::convert::From<&#name> for i64 {
            fn from(value: &#name) -> Self {
                match value {
                    #(#to_integer_ref_variants,)*
                }
            }
        }

        impl ::core::convert::TryFrom<i64> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: i64) -> ::core::result::Result<Self, Self::Error> {
                ::core::result::Result::Ok(match value {
                    #(#from_integer_variants,)*
                    _ => return ::core::result::Result::Err(drizzle::error::DrizzleError::Mapping(drizzle::core::alloc::format!("{value}").into())),
                })
            }
        }

        impl ::core::convert::TryFrom<&i64> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: &i64) -> ::core::result::Result<Self, Self::Error> {
                let value = *value;
                ::core::result::Result::Ok(match value {
                    #(#from_integer_variants,)*
                    _ => return ::core::result::Result::Err(drizzle::error::DrizzleError::Mapping(drizzle::core::alloc::format!("{value}").into())),
                })
            }
        }

        // Generic Option implementation - works for any type that converts to the enum
        impl<__T> ::core::convert::TryFrom<::core::option::Option<__T>> for #name
        where
            __T: ::core::convert::TryInto<#name>,
            __T::Error: ::core::convert::Into<drizzle::error::DrizzleError>,
        {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: ::core::option::Option<__T>) -> ::core::result::Result<Self, Self::Error> {
                match value {
                    ::core::option::Option::Some(inner) => inner.try_into().map_err(::core::convert::Into::into),
                    ::core::option::Option::None => ::core::result::Result::Err(drizzle::error::DrizzleError::Mapping("Cannot convert None to enum".into())),
                }
            }
        }
        // Integer type conversions - all delegate to i64 conversion
        // Using macro-generated implementations for cleaner code
        drizzle::core::impl_try_from_int!(#name => isize, usize, i32, u32, i16, u16, i8, u8);

        // Implement Display for the enum
        impl ::core::fmt::Display for #name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                match self {
                    #(#display_variants)*
                }
            }
        }

        impl ::core::convert::From<#name> for &str {
            fn from(value: #name) -> Self {
                match value {
                    #(#to_str_variants,)*
                }
            }
        }

        impl ::core::convert::From<&#name> for &str {
            fn from(value: &#name) -> Self {
                match value {
                    #(#to_str_ref_variants,)*
                }
            }
        }

        impl ::core::convert::AsRef<str> for #name {
            fn as_ref(&self) -> &str {
                match self {
                    #(#to_str_variants,)*
                }
            }
        }

        impl ::core::convert::TryFrom<&str> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: &str) -> ::core::result::Result<Self, Self::Error> {
                ::core::result::Result::Ok(match value {
                    #(#from_str_variants)*
                    _ => return ::core::result::Result::Err(drizzle::error::DrizzleError::Mapping(drizzle::core::alloc::format!("{value}").into())),
                })
            }
        }

        impl ::core::convert::TryFrom<&drizzle::core::alloc::string::String> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: &drizzle::core::alloc::string::String) -> ::core::result::Result<Self, Self::Error> {
                <#name as ::core::str::FromStr>::from_str(value)
            }
        }

        impl ::core::convert::TryFrom<drizzle::core::alloc::string::String> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: drizzle::core::alloc::string::String) -> ::core::result::Result<Self, Self::Error> {
                <#name as ::core::str::FromStr>::from_str(&value)
            }
        }


        // Implement FromStr for the enum with String as the error type
        impl ::core::str::FromStr for #name {
            type Err = drizzle::error::DrizzleError;

            fn from_str(s: &str) -> ::core::result::Result<Self, Self::Err> {
                ::core::result::Result::Ok(match s {
                    #(#from_str_variants)*
                    _ => return ::core::result::Result::Err(drizzle::error::DrizzleError::Mapping(drizzle::core::alloc::format!("{s}").into())),
                })
            }
        }

    };

    // Add rusqlite FromSql/ToSql implementations when the feature is enabled
    #[cfg(feature = "rusqlite")]
    let rusqlite_from_sql = if is_integer_storage {
        quote! {
            match value {
                drizzle::sqlite::rusqlite::types::ValueRef::Integer(value) => {
                    Self::try_from(value)
                        .map_err(|_| drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType)
                }
                _ => ::core::result::Result::Err(
                    drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType
                ),
            }
        }
    } else {
        quote! {
            match value {
                drizzle::sqlite::rusqlite::types::ValueRef::Text(value) => {
                    let value = ::core::str::from_utf8(value)
                        .map_err(|_| drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType)?;
                    Self::try_from(value)
                        .map_err(|_| drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType)
                }
                _ => ::core::result::Result::Err(
                    drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType
                ),
            }
        }
    };

    #[cfg(feature = "rusqlite")]
    let rusqlite_to_sql = if is_integer_storage {
        quote! {
            impl drizzle::sqlite::rusqlite::types::ToSql for #name {
                fn to_sql(&self) -> drizzle::sqlite::rusqlite::Result<drizzle::sqlite::rusqlite::types::ToSqlOutput<'_>> {
                    let value: i64 = self.into();
                    ::core::result::Result::Ok(
                        drizzle::sqlite::rusqlite::types::ToSqlOutput::Owned(
                            drizzle::sqlite::rusqlite::types::Value::Integer(value)
                        )
                    )
                }
            }
        }
    } else {
        quote! {
            impl drizzle::sqlite::rusqlite::types::ToSql for #name {
                fn to_sql(&self) -> drizzle::sqlite::rusqlite::Result<drizzle::sqlite::rusqlite::types::ToSqlOutput<'_>> {
                    let value: &str = self.into();
                    ::core::result::Result::Ok(
                        drizzle::sqlite::rusqlite::types::ToSqlOutput::Borrowed(
                            drizzle::sqlite::rusqlite::types::ValueRef::Text(value.as_bytes())
                        )
                    )
                }
            }
        }
    };

    #[cfg(feature = "rusqlite")]
    let rusqlite_impls = quote! {
        impl drizzle::sqlite::rusqlite::types::FromSql for #name {
            fn column_result(value: drizzle::sqlite::rusqlite::types::ValueRef<'_>) -> drizzle::sqlite::rusqlite::types::FromSqlResult<Self> {
                #rusqlite_from_sql
            }
        }

        #rusqlite_to_sql
    };

    #[cfg(not(feature = "rusqlite"))]
    let rusqlite_impls = quote! {};

    #[cfg(feature = "turso")]
    let turso_impls = if is_integer_storage {
        quote! {
            impl drizzle::sqlite::turso::IntoValue for #name {
                fn into_value(self) -> drizzle::sqlite::turso::Result<drizzle::sqlite::turso::Value> {
                    Ok(drizzle::sqlite::turso::Value::Integer(self.into()))
                }
            }

            impl drizzle::sqlite::turso::IntoValue for &#name {
                fn into_value(self) -> drizzle::sqlite::turso::Result<drizzle::sqlite::turso::Value> {
                    Ok(drizzle::sqlite::turso::Value::Integer(self.into()))
                }
            }
        }
    } else {
        quote! {
            impl drizzle::sqlite::turso::IntoValue for #name {
                fn into_value(self) -> drizzle::sqlite::turso::Result<drizzle::sqlite::turso::Value> {
                    Ok(drizzle::sqlite::turso::Value::Text(drizzle::core::alloc::string::ToString::to_string(&self)))
                }
            }

            impl drizzle::sqlite::turso::IntoValue for &#name {
                fn into_value(self) -> drizzle::sqlite::turso::Result<drizzle::sqlite::turso::Value> {
                    Ok(drizzle::sqlite::turso::Value::Text(drizzle::core::alloc::string::ToString::to_string(&self)))
                }
            }
        }
    };
    #[cfg(not(feature = "turso"))]
    let turso_impls = quote! {};

    #[cfg(feature = "libsql")]
    let libsql_impls = if is_integer_storage {
        quote! {
            impl From<#name> for drizzle::sqlite::libsql::Value {
                fn from(value: #name) -> Self {
                    Self::Integer(value.into())
                }
            }

            impl From<&#name> for drizzle::sqlite::libsql::Value {
                fn from(value: &#name) -> Self {
                    Self::Integer(value.into())
                }
            }
        }
    } else {
        quote! {
            impl From<#name> for drizzle::sqlite::libsql::Value {
                fn from(value: #name) -> Self {
                    Self::Text(drizzle::core::alloc::string::ToString::to_string(&value))
                }
            }

            impl From<&#name> for drizzle::sqlite::libsql::Value {
                fn from(value: &#name) -> Self {
                    Self::Text(drizzle::core::alloc::string::ToString::to_string(&value))
                }
            }
        }
    };
    #[cfg(not(feature = "libsql"))]
    let libsql_impls = quote! {};

    let decode = quote!(<_ as drizzle::sqlite::traits::DrizzleRowByIndex>::get_column(row, offset));
    let row_impls = driver_rows()
        .into_iter()
        .map(|driver| driver.row.decode_impls(name, &[name], &decode, None));

    let drizzle_sqlite_column_impl = if is_integer_storage {
        quote! {
            impl drizzle::sqlite::traits::DrizzleSQLiteColumn for #name {
                type SQLType = drizzle::sqlite::types::Integer;
                const IS_EXPRESSION: bool = true;

                fn decode(value: drizzle::sqlite::values::SQLiteValueRef<'_>) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    match value {
                        drizzle::sqlite::values::SQLiteValueRef::Integer(value) => Self::try_from(value).map_err(::core::convert::Into::into),
                        drizzle::sqlite::values::SQLiteValueRef::Text(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert TEXT to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Real(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert REAL to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Blob(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert BLOB to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Null => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert NULL to {}", #type_name).into()
                        )),
                    }
                }

                fn encode(&self) -> drizzle::sqlite::values::SQLiteValue<'_> {
                    let integer: i64 = self.into();
                    drizzle::sqlite::values::SQLiteValue::Integer(integer)
                }
            }
        }
    } else {
        quote! {
            impl drizzle::sqlite::traits::DrizzleSQLiteColumn for #name {
                type SQLType = drizzle::sqlite::types::Text;
                const IS_EXPRESSION: bool = true;

                fn decode(value: drizzle::sqlite::values::SQLiteValueRef<'_>) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    match value {
                        drizzle::sqlite::values::SQLiteValueRef::Integer(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert INTEGER to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Text(value) => Self::try_from(value).map_err(::core::convert::Into::into),
                        drizzle::sqlite::values::SQLiteValueRef::Real(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert REAL to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Blob(_) => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert BLOB to {}", #type_name).into()
                        )),
                        drizzle::sqlite::values::SQLiteValueRef::Null => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("cannot convert NULL to {}", #type_name).into()
                        )),
                    }
                }

                fn encode(&self) -> drizzle::sqlite::values::SQLiteValue<'_> {
                    let text: &str = self.into();
                    drizzle::sqlite::values::SQLiteValue::Text(drizzle::core::alloc::borrow::Cow::Borrowed(text))
                }
            }
        }
    };

    let enum_variant_entries: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            let label = variant_label(ident);
            quote! { drizzle::core::EnumVariantRef { label: #label, discriminant: #value } }
        })
        .collect();
    // A column `DEFAULT` writes what the column stores: the discriminant of
    // an integer-stored enum, the quoted label otherwise.
    let default_literals: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            if is_integer_storage {
                value.to_string()
            } else {
                format!("'{ident}'")
            }
        })
        .collect();
    let enum_variants_impl = quote! {
        impl drizzle::core::SQLEnumVariants for #name {
            const VARIANTS: &'static [drizzle::core::EnumVariantRef] = &[#(#enum_variant_entries),*];
            const DEFAULT_LITERALS: &'static [&'static str] = &[#(#default_literals),*];
        }
    };

    Ok(quote! {
        #base_impls
        #enum_variants_impl
        #rusqlite_impls
        #turso_impls
        #libsql_impls
        #(#row_impls)*

        // DrizzleSQLiteColumn supplies schema metadata plus read/write conversion.
        // FromSQLiteValue is provided by the blanket DrizzleSQLiteColumn impl.
        #drizzle_sqlite_column_impl

        // ToSQL implementation (delegates to From)
        impl<'a> drizzle::core::ToSQL<'a, drizzle::sqlite::values::SQLiteValue<'a>> for #name {
            fn to_sql(&self) -> drizzle::core::SQL<'a, drizzle::sqlite::values::SQLiteValue<'a>> {
                let owned = <#name as drizzle::sqlite::traits::DrizzleSQLiteColumn>::encode(self).into_owned();
                let value: drizzle::sqlite::values::SQLiteValue<'a> = owned.into();
                value.into()
            }
        }

        impl<'a> drizzle::core::expr::Expr<'a, drizzle::sqlite::values::SQLiteValue<'a>> for #name {
            type SQLType = #enum_sql_type;
            type Nullable = drizzle::core::expr::NonNull;
            type Aggregate = drizzle::core::expr::Scalar;
        }

        // Implement ValueTypeForDialect so enums can be used as bind parameters
        impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::SQLiteDialect> for #name {
            type SQLType = #enum_sql_type;
        }

        impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::SQLiteDialect> for &#name {
            type SQLType = #enum_sql_type;
        }

        // TryFrom<SQLiteValue> for the enum (read path via Drizzle value layer)
        impl<'a> ::core::convert::TryFrom<drizzle::sqlite::values::SQLiteValue<'a>> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: drizzle::sqlite::values::SQLiteValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                value.convert()
            }
        }

        impl<'a> ::core::convert::TryFrom<&drizzle::sqlite::values::SQLiteValue<'a>> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: &drizzle::sqlite::values::SQLiteValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                value.convert_ref()
            }
        }

        impl drizzle::core::SchemaItemTables for #name {
            type Tables = drizzle::core::Nil;
        }

        impl drizzle::core::expr::ExprSources for #name {
            type Sources = ();
        }

        impl drizzle::core::expr::HasAggStatus for #name {
            type Status = drizzle::core::expr::AllScalar;
        }
    })
}
