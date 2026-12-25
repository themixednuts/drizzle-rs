use drizzle_migrations::attributes::variant_label;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{Attribute, DataEnum, Error, Fields, Ident};

use super::string_literal;
use crate::common::enum_utils::has_helper_attribute;

/// Generate the driver-neutral implementation for an inline MySQL `ENUM`.
pub fn generate_enum_impl(
    name: &Ident,
    data: &DataEnum,
    attrs: &[Attribute],
) -> syn::Result<TokenStream> {
    if data.variants.is_empty() {
        return Err(Error::new_spanned(
            name,
            "MySQLEnum requires at least one variant",
        ));
    }

    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(Error::new_spanned(
                variant,
                "MySQLEnum only supports fieldless variants",
            ));
        }
        if variant.discriminant.is_some() {
            return Err(Error::new_spanned(
                variant,
                "MySQLEnum variants cannot have explicit discriminants",
            ));
        }
    }

    if attrs
        .iter()
        .any(|attribute| attribute.path().is_ident("repr"))
    {
        return Err(Error::new_spanned(
            name,
            "MySQLEnum does not support #[repr(...)]; MySQL ENUM values are textual labels",
        ));
    }

    let type_name = name.unraw().to_string();
    let variants: Vec<_> = data.variants.iter().map(|variant| &variant.ident).collect();
    let variant_names: Vec<_> = variants
        .iter()
        .map(|variant| variant_label(variant))
        .collect();
    if let Some(label) = variant_names
        .iter()
        .find(|label| label.contains(['\'', '\\']))
    {
        return Err(Error::new_spanned(
            name,
            format!(
                "MySQLEnum label `{label}` contains a quote or backslash whose meaning depends on MySQL SQL mode"
            ),
        ));
    }
    let sql_type = format!(
        "ENUM({})",
        variant_names
            .iter()
            .map(|variant| string_literal(variant))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // Reads one of this enum's MySQL labels from `value: &str`. The decode
    // paths below use it rather than `FromStr`, which another enum derive may
    // own (and which keeps a raw identifier's `r#`).
    let parse_label = quote! {
        match value {
            #(#variant_names => ::core::result::Result::Ok(#name::#variants),)*
            _ => ::core::result::Result::Err(
                drizzle::error::DrizzleError::ConversionError(
                    drizzle::core::alloc::format!(
                        "invalid {} value: {value}",
                        #type_name,
                    )
                    .into(),
                ),
            ),
        }
    };

    // Dialect-neutral impls, left to `SQLiteEnum` / `PostgresEnum` when the
    // enum also derives one of them (see `has_helper_attribute`).
    let emits_shared_impls = !has_helper_attribute(attrs, "sqlite_enum")
        && !has_helper_attribute(attrs, "postgres_enum");
    let shared_impls = if emits_shared_impls {
        quote! {
            impl ::core::fmt::Display for #name {
                fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    formatter.write_str(
                        <Self as drizzle::mysql::traits::MySQLEnum>::variant_name(self),
                    )
                }
            }

            impl ::core::convert::AsRef<str> for #name {
                fn as_ref(&self) -> &str {
                    <Self as drizzle::mysql::traits::MySQLEnum>::variant_name(self)
                }
            }

            impl ::core::str::FromStr for #name {
                type Err = drizzle::error::DrizzleError;

                fn from_str(value: &str) -> ::core::result::Result<Self, Self::Err> {
                    #parse_label
                }
            }

            impl ::core::convert::TryFrom<&str> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: &str) -> ::core::result::Result<Self, Self::Error> {
                    value.parse()
                }
            }

            impl ::core::convert::TryFrom<drizzle::core::alloc::string::String> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: drizzle::core::alloc::string::String) -> ::core::result::Result<Self, Self::Error> {
                    value.parse()
                }
            }

            impl ::core::convert::TryFrom<&drizzle::core::alloc::string::String> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: &drizzle::core::alloc::string::String) -> ::core::result::Result<Self, Self::Error> {
                    value.parse()
                }
            }

            impl drizzle::core::expr::ExprSources for #name {
                type Sources = ();
            }

            impl drizzle::core::expr::HasAggStatus for #name {
                type Status = drizzle::core::expr::AllScalar;
            }
        }
    } else {
        quote! {}
    };

    Ok(quote! {
        #shared_impls

        impl drizzle::mysql::traits::MySQLEnum for #name {
            const SQL_TYPE: &'static str = #sql_type;
            const VARIANTS: &'static [&'static str] = &[#(#variant_names),*];

            fn variant_name(&self) -> &'static str {
                match self {
                    #(Self::#variants => #variant_names,)*
                }
            }

        }

        impl<'a> ::core::convert::From<#name> for drizzle::mysql::values::MySQLValue<'a> {
            fn from(value: #name) -> Self {
                Self::from(
                    <#name as drizzle::mysql::traits::MySQLEnum>::variant_name(&value),
                )
            }
        }

        impl<'a> ::core::convert::From<&#name> for drizzle::mysql::values::MySQLValue<'a> {
            fn from(value: &#name) -> Self {
                Self::from(
                    <#name as drizzle::mysql::traits::MySQLEnum>::variant_name(value),
                )
            }
        }

        impl<'a> ::core::convert::TryFrom<drizzle::mysql::values::MySQLValue<'a>> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: drizzle::mysql::values::MySQLValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                match value {
                    drizzle::mysql::values::MySQLValue::Bytes(value) => {
                        let value = ::core::str::from_utf8(value.as_ref()).map_err(|error| {
                            drizzle::error::DrizzleError::ConversionError(drizzle::core::alloc::format!("{error}").into())
                        })?;
                        #parse_label
                    }
                    _ => ::core::result::Result::Err(
                        drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!(
                                "cannot convert non-text MySQL value to {}",
                                #type_name,
                            )
                            .into(),
                        ),
                    ),
                }
            }
        }

        impl<'a> drizzle::core::ToSQL<'a, drizzle::mysql::values::MySQLValue<'a>> for #name {
            fn to_sql(&self) -> drizzle::core::SQL<'a, drizzle::mysql::values::MySQLValue<'a>> {
                let value: drizzle::mysql::values::MySQLValue<'a> = self.into();
                value.into()
            }
        }

        impl<'a> drizzle::core::expr::Expr<'a, drizzle::mysql::values::MySQLValue<'a>> for #name {
            type SQLType = drizzle::mysql::types::Enum;
            type Nullable = drizzle::core::expr::NonNull;
            type Aggregate = drizzle::core::expr::Scalar;
        }

        impl drizzle::core::ValueTypeForDialect<drizzle::mysql::MySQLDialect> for #name {
            type SQLType = drizzle::mysql::types::Enum;
        }

        impl drizzle::core::ValueTypeForDialect<drizzle::mysql::MySQLDialect> for &#name {
            type SQLType = drizzle::mysql::types::Enum;
        }

        impl<'__drizzle_row, __DrizzleRow: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
            drizzle::core::FromDrizzleRow<
                drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
            > for #name
        {
            const COLUMN_COUNT: usize = 1;

            fn from_row_at(
                row: &drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>,
                offset: usize,
            ) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                let value = <drizzle::core::alloc::string::String as drizzle::core::FromDrizzleRow<
                    drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
                >>::from_row_at(row, offset)?;
                let value = value.as_str();
                #parse_label
            }
        }
    })
}
