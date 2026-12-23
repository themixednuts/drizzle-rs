use crate::common::enum_utils::{
    has_explicit_discriminants, has_integer_repr, resolve_discriminants, validate_marker_attribute,
};
use crate::paths::{core as core_paths, sqlite as sqlite_paths};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Attribute, DataEnum, Ident};
// Generate implementation for text-based enum representation
pub fn generate_enum_impl(
    name: &Ident,
    data: &DataEnum,
    attrs: &[Attribute],
) -> syn::Result<TokenStream> {
    // Get paths for fully-qualified types
    let drizzle_error = core_paths::drizzle_error();
    let schema_item_tables = core_paths::schema_item_tables();
    let type_set_nil = core_paths::type_set_nil();
    // Only the driver-specific impls below use these two.
    #[allow(unused_variables)]
    let row_column_list = core_paths::row_column_list();
    #[allow(unused_variables)]
    let type_set_cons = core_paths::type_set_cons();
    let impl_try_from_int = core_paths::impl_try_from_int();
    let value_type_for_dialect = core_paths::value_type_for_dialect();
    let sqlite_dialect = core_paths::sqlite_dialect();
    let sqlite_value = sqlite_paths::sqlite_value();
    let sqlite_value_ref = sqlite_paths::sqlite_value_ref();
    let sqlite_types = sqlite_paths::types();
    let core_expr = core_paths::expr();

    // `#[sqlite_enum]` marks an enum that also derives `PostgresEnum` or
    // `MySQLEnum`; those then leave the dialect-neutral impls to this derive.
    validate_marker_attribute(attrs, "sqlite_enum")?;

    let display_variants = data.variants.iter().map(|variant| {
        let variant_name = &variant.ident;
        let variant_str = variant_name.to_string();

        quote! {
            #name::#variant_name => write!(f, #variant_str),
        }
    });

    let to_str_variants: Vec<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;

            quote! {
                #name::#ident => stringify!(#ident)
            }
        })
        .collect();

    let to_str_ref_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;

            quote! {
                &#name::#ident => stringify!(#ident)
            }
        })
        .collect();

    let from_str_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;

            quote! {
                stringify!(#ident) => #name::#ident,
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
        quote! { #sqlite_types::Integer }
    } else {
        quote! { #sqlite_types::Text }
    };

    let base_impls = quote! {

        impl ::std::convert::From<#name> for i64 {
            fn from(value: #name) -> Self {
                match value {
                    #(#to_integer_variants,)*
                }
            }
        }

        impl ::std::convert::From<&#name> for i64 {
            fn from(value: &#name) -> Self {
                match value {
                    #(#to_integer_ref_variants,)*
                }
            }
        }

        impl ::std::convert::TryFrom<i64> for #name {
            type Error = #drizzle_error;

            fn try_from(value: i64) -> ::std::result::Result<Self, Self::Error> {
                ::std::result::Result::Ok(match value {
                    #(#from_integer_variants,)*
                    _ => return ::std::result::Result::Err(#drizzle_error::Mapping(::std::format!("{value}").into())),
                })
            }
        }

        impl ::std::convert::TryFrom<&i64> for #name {
            type Error = #drizzle_error;

            fn try_from(value: &i64) -> ::std::result::Result<Self, Self::Error> {
                let value = *value;
                ::std::result::Result::Ok(match value {
                    #(#from_integer_variants,)*
                    _ => return ::std::result::Result::Err(#drizzle_error::Mapping(::std::format!("{value}").into())),
                })
            }
        }

        // Generic Option implementation - works for any T that can convert to the enum
        impl<T> ::std::convert::TryFrom<::std::option::Option<T>> for #name
        where
            T: ::std::convert::TryInto<#name>,
            T::Error: ::std::convert::Into<#drizzle_error>,
        {
            type Error = #drizzle_error;

            fn try_from(value: ::std::option::Option<T>) -> ::std::result::Result<Self, Self::Error> {
                match value {
                    ::std::option::Option::Some(inner) => inner.try_into().map_err(::std::convert::Into::into),
                    ::std::option::Option::None => ::std::result::Result::Err(#drizzle_error::Mapping("Cannot convert None to enum".into())),
                }
            }
        }
        // Integer type conversions - all delegate to i64 conversion
        // Using macro-generated implementations for cleaner code
        #impl_try_from_int!(#name => isize, usize, i32, u32, i16, u16, i8, u8);

        // Implement Display for the enum
        impl ::std::fmt::Display for #name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                match self {
                    #(#display_variants)*
                }
            }
        }

        impl ::std::convert::From<#name> for &str {
            fn from(value: #name) -> Self {
                match value {
                    #(#to_str_variants,)*
                }
            }
        }

        impl ::std::convert::From<&#name> for &str {
            fn from(value: &#name) -> Self {
                match value {
                    #(#to_str_ref_variants,)*
                }
            }
        }

        impl ::std::convert::AsRef<str> for #name {
            fn as_ref(&self) -> &str {
                match self {
                    #(#to_str_variants,)*
                }
            }
        }

        impl ::std::convert::TryFrom<&str> for #name {
            type Error = #drizzle_error;

            fn try_from(value: &str) -> ::std::result::Result<Self, Self::Error> {
                ::std::result::Result::Ok(match value {
                    #(#from_str_variants)*
                    _ => return ::std::result::Result::Err(#drizzle_error::Mapping(::std::format!("{value}").into())),
                })
            }
        }

        impl ::std::convert::TryFrom<&::std::string::String> for #name {
            type Error = #drizzle_error;

            fn try_from(value: &::std::string::String) -> ::std::result::Result<Self, Self::Error> {
                <#name as ::std::str::FromStr>::from_str(value)
            }
        }

        impl ::std::convert::TryFrom<::std::string::String> for #name {
            type Error = #drizzle_error;

            fn try_from(value: ::std::string::String) -> ::std::result::Result<Self, Self::Error> {
                <#name as ::std::str::FromStr>::from_str(&value)
            }
        }


        // Implement FromStr for the enum with String as the error type
        impl ::std::str::FromStr for #name {
            type Err = #drizzle_error;

            fn from_str(s: &str) -> ::std::result::Result<Self, Self::Err> {
                ::std::result::Result::Ok(match s {
                    #(#from_str_variants)*
                    _ => return ::std::result::Result::Err(#drizzle_error::Mapping(::std::format!("{s}").into())),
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
                _ => ::std::result::Result::Err(
                    drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType
                ),
            }
        }
    } else {
        quote! {
            match value {
                drizzle::sqlite::rusqlite::types::ValueRef::Text(value) => {
                    let value = ::std::str::from_utf8(value)
                        .map_err(|_| drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType)?;
                    Self::try_from(value)
                        .map_err(|_| drizzle::sqlite::rusqlite::types::FromSqlError::InvalidType)
                }
                _ => ::std::result::Result::Err(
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
                    ::std::result::Result::Ok(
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
                    ::std::result::Result::Ok(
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
                    Ok(drizzle::sqlite::turso::Value::Text(self.to_string()))
                }
            }

            impl drizzle::sqlite::turso::IntoValue for &#name {
                fn into_value(self) -> drizzle::sqlite::turso::Result<drizzle::sqlite::turso::Value> {
                    Ok(drizzle::sqlite::turso::Value::Text(self.to_string()))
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
                    Self::Text(value.to_string())
                }
            }

            impl From<&#name> for drizzle::sqlite::libsql::Value {
                fn from(value: &#name) -> Self {
                    Self::Text(value.to_string())
                }
            }
        }
    };
    #[cfg(not(feature = "libsql"))]
    let libsql_impls = quote! {};

    #[cfg(feature = "rusqlite")]
    let row_column_list_rusqlite = quote! {
        impl<'__drizzle_r> #row_column_list<drizzle::sqlite::rusqlite::Row<'__drizzle_r>> for #name {
            type Columns = #type_set_cons<#name, #type_set_nil>;
        }

        impl<'__drizzle_r> drizzle::core::FromDrizzleRow<drizzle::sqlite::rusqlite::Row<'__drizzle_r>> for #name {
            const COLUMN_COUNT: usize = 1;

            fn from_row_at(
                row: &drizzle::sqlite::rusqlite::Row<'__drizzle_r>,
                offset: usize,
            ) -> ::std::result::Result<Self, #drizzle_error> {
                <drizzle::sqlite::rusqlite::Row<'__drizzle_r> as drizzle::sqlite::traits::DrizzleRowByIndex>::get_column(row, offset)
            }
        }
    };
    #[cfg(not(feature = "rusqlite"))]
    let row_column_list_rusqlite = quote! {};

    #[cfg(feature = "libsql")]
    let row_column_list_libsql = quote! {
        impl #row_column_list<drizzle::sqlite::libsql::Row> for #name {
            type Columns = #type_set_cons<#name, #type_set_nil>;
        }

        impl drizzle::core::FromDrizzleRow<drizzle::sqlite::libsql::Row> for #name {
            const COLUMN_COUNT: usize = 1;

            fn from_row_at(
                row: &drizzle::sqlite::libsql::Row,
                offset: usize,
            ) -> ::std::result::Result<Self, #drizzle_error> {
                <drizzle::sqlite::libsql::Row as drizzle::sqlite::traits::DrizzleRowByIndex>::get_column(row, offset)
            }
        }
    };
    #[cfg(not(feature = "libsql"))]
    let row_column_list_libsql = quote! {};

    #[cfg(feature = "turso")]
    let row_column_list_turso = quote! {
        impl #row_column_list<drizzle::sqlite::turso::Row> for #name {
            type Columns = #type_set_cons<#name, #type_set_nil>;
        }

        impl drizzle::core::FromDrizzleRow<drizzle::sqlite::turso::Row> for #name {
            const COLUMN_COUNT: usize = 1;

            fn from_row_at(
                row: &drizzle::sqlite::turso::Row,
                offset: usize,
            ) -> ::std::result::Result<Self, #drizzle_error> {
                <drizzle::sqlite::turso::Row as drizzle::sqlite::traits::DrizzleRowByIndex>::get_column(row, offset)
            }
        }
    };
    #[cfg(not(feature = "turso"))]
    let row_column_list_turso = quote! {};

    let drizzle_sqlite_column = sqlite_paths::drizzle_sqlite_column();

    let drizzle_sqlite_column_impl = if is_integer_storage {
        quote! {
            impl #drizzle_sqlite_column for #name {
                type SQLType = #sqlite_types::Integer;

                fn decode(value: #sqlite_value_ref<'_>) -> ::std::result::Result<Self, #drizzle_error> {
                    match value {
                        #sqlite_value_ref::Integer(value) => Self::try_from(value).map_err(::std::convert::Into::into),
                        #sqlite_value_ref::Text(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert TEXT to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Real(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert REAL to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Blob(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert BLOB to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Null => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert NULL to {}", stringify!(#name)).into()
                        )),
                    }
                }

                fn encode(&self) -> #sqlite_value<'_> {
                    let integer: i64 = self.into();
                    #sqlite_value::Integer(integer)
                }
            }
        }
    } else {
        quote! {
            impl #drizzle_sqlite_column for #name {
                type SQLType = #sqlite_types::Text;

                fn decode(value: #sqlite_value_ref<'_>) -> ::std::result::Result<Self, #drizzle_error> {
                    match value {
                        #sqlite_value_ref::Integer(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert INTEGER to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Text(value) => Self::try_from(value).map_err(::std::convert::Into::into),
                        #sqlite_value_ref::Real(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert REAL to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Blob(_) => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert BLOB to {}", stringify!(#name)).into()
                        )),
                        #sqlite_value_ref::Null => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("cannot convert NULL to {}", stringify!(#name)).into()
                        )),
                    }
                }

                fn encode(&self) -> #sqlite_value<'_> {
                    let text: &str = self.into();
                    #sqlite_value::Text(::std::borrow::Cow::Borrowed(text))
                }
            }
        }
    };

    let to_sql = core_paths::to_sql_trait();
    let sql = core_paths::sql();

    let enum_variant_ref = core_paths::enum_variant_ref();
    let sql_enum_variants = core_paths::sql_enum_variants();
    let enum_variant_entries: Box<[_]> = resolved
        .iter()
        .map(|(ident, value)| {
            let label = ident.to_string();
            quote! { #enum_variant_ref { label: #label, discriminant: #value } }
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
        impl #sql_enum_variants for #name {
            const VARIANTS: &'static [#enum_variant_ref] = &[#(#enum_variant_entries),*];
            const DEFAULT_LITERALS: &'static [&'static str] = &[#(#default_literals),*];
        }
    };

    Ok(quote! {
        #base_impls
        #enum_variants_impl
        #rusqlite_impls
        #turso_impls
        #libsql_impls
        #row_column_list_rusqlite
        #row_column_list_libsql
        #row_column_list_turso

        // DrizzleSQLiteColumn supplies schema metadata plus read/write conversion.
        // FromSQLiteValue is provided by the blanket DrizzleSQLiteColumn impl.
        #drizzle_sqlite_column_impl

        // ToSQL implementation (delegates to From)
        impl<'a> #to_sql<'a, #sqlite_value<'a>> for #name {
            fn to_sql(&self) -> #sql<'a, #sqlite_value<'a>> {
                let owned = <#name as #drizzle_sqlite_column>::encode(self).into_owned();
                let value: #sqlite_value<'a> = owned.into();
                value.into()
            }
        }

        // Implement ValueTypeForDialect so enums can be used as bind parameters
        impl #value_type_for_dialect<#sqlite_dialect> for #name {
            type SQLType = #enum_sql_type;
        }

        impl #value_type_for_dialect<#sqlite_dialect> for &#name {
            type SQLType = #enum_sql_type;
        }

        // TryFrom<SQLiteValue> for the enum (read path via Drizzle value layer)
        impl<'a> ::std::convert::TryFrom<#sqlite_value<'a>> for #name {
            type Error = #drizzle_error;

            fn try_from(value: #sqlite_value<'a>) -> ::std::result::Result<Self, Self::Error> {
                value.convert()
            }
        }

        impl<'a> ::std::convert::TryFrom<&#sqlite_value<'a>> for #name {
            type Error = #drizzle_error;

            fn try_from(value: &#sqlite_value<'a>) -> ::std::result::Result<Self, Self::Error> {
                value.convert_ref()
            }
        }

        impl #schema_item_tables for #name {
            type Tables = #type_set_nil;
        }

        impl #core_expr::ExprSources for #name {
            type Sources = ();
        }

        impl #core_expr::HasAggStatus for #name {
            type Status = #core_expr::AllScalar;
        }
    })
}
