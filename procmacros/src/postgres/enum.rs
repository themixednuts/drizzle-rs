use crate::common::enum_utils::{
    has_explicit_discriminants, has_helper_attribute, integer_repr, resolve_discriminants,
};
use drizzle_migrations::attributes::variant_label;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{Attribute, DataEnum, Ident};

/// Options from the `#[postgres_enum(...)]` helper attribute.
#[derive(Default)]
struct EnumOptions {
    /// `schema = "..."`: where the native type is created. `None` is the
    /// default `public` schema.
    schema: Option<String>,
    /// `text`: store the variant name in a TEXT column instead of a native
    /// enum type.
    text: bool,
}

/// Parse the optional `#[postgres_enum(...)]` helper attribute. A bare
/// `#[postgres_enum]` sets no option; it marks an enum that also derives
/// `MySQLEnum` (see `has_helper_attribute`).
fn parse_enum_options(attrs: &[Attribute]) -> syn::Result<EnumOptions> {
    let mut options = EnumOptions::default();
    for attr in attrs {
        if !attr.path().is_ident("postgres_enum") || matches!(attr.meta, syn::Meta::Path(_)) {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("schema") {
                let lit: syn::LitStr = meta.value()?.parse()?;
                let value = lit.value();
                if value.is_empty() {
                    return Err(meta.error("schema name must not be empty"));
                }
                options.schema = Some(value);
                Ok(())
            } else if meta.path.is_ident("text") {
                options.text = true;
                Ok(())
            } else {
                Err(meta.error(
                    "unrecognized #[postgres_enum(...)] attribute; supported: schema = \"...\", text",
                ))
            }
        })?;
    }
    Ok(options)
}

/// Column of an integer-stored enum: sized by its `#[repr(...)]`, `integer`
/// for an enum with explicit discriminants and no repr.
#[derive(Clone, Copy)]
enum IntegerColumn {
    Smallint,
    Integer,
    Bigint,
}

impl IntegerColumn {
    fn from_repr(repr: Option<&Ident>) -> Self {
        match repr.map(ToString::to_string).as_deref() {
            Some("i8" | "u8" | "i16") => Self::Smallint,
            Some("i64" | "u32" | "u64") => Self::Bigint,
            _ => Self::Integer,
        }
    }

    const fn sql_type(self) -> &'static str {
        match self {
            Self::Smallint => "smallint",
            Self::Integer => "integer",
            Self::Bigint => "bigint",
        }
    }

    /// The Rust integer the column reads and writes.
    fn rust_type(self) -> TokenStream {
        match self {
            Self::Smallint => quote!(i16),
            Self::Integer => quote!(i32),
            Self::Bigint => quote!(i64),
        }
    }

    /// The `PostgresValue` variant holding that integer.
    fn value_variant(self) -> TokenStream {
        match self {
            Self::Smallint => quote!(Smallint),
            Self::Integer => quote!(Integer),
            Self::Bigint => quote!(Bigint),
        }
    }

    /// The `drizzle::postgres::types` marker for the column.
    fn type_marker(self) -> TokenStream {
        match self {
            Self::Smallint => quote!(Int2),
            Self::Integer => quote!(Int4),
            Self::Bigint => quote!(Int8),
        }
    }

    /// The driver's `Type` constant for the column.
    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    fn driver_type(self) -> TokenStream {
        match self {
            Self::Smallint => quote!(INT2),
            Self::Integer => quote!(INT4),
            Self::Bigint => quote!(INT8),
        }
    }

    /// `value` as a literal of the column's Rust integer, or `None` when it
    /// doesn't fit.
    fn literal(self, value: i64) -> Option<TokenStream> {
        match self {
            Self::Smallint => i16::try_from(value).ok().map(|v| quote!(#v)),
            Self::Integer => i32::try_from(value).ok().map(|v| quote!(#v)),
            Self::Bigint => Some(quote!(#value)),
        }
    }
}

// Generate implementation for PostgreSQL enum representation following SQLite pattern
pub fn generate_enum_impl(
    name: &Ident,
    data: &DataEnum,
    attrs: &[Attribute],
) -> syn::Result<TokenStream> {
    let Some(first_variant) = data.variants.first().map(|v| &v.ident) else {
        return Err(syn::Error::new_spanned(
            name,
            "#[derive(PostgresEnum)] requires at least one variant",
        ));
    };
    let labels = data.variants.iter().map(|v| variant_label(&v.ident));
    let labels: Vec<_> = labels.collect();
    let type_name = name.unraw().to_string();

    // Optional `#[postgres_enum(schema = "...")]` — where the type is created.
    let options = parse_enum_options(attrs)?;
    let enum_schema = options.schema;
    let is_text_storage = options.text;
    // `#[sqlite_enum]`: `SQLiteEnum` also sits on this enum and emits the
    // dialect-neutral impls.
    let emits_shared_impls = !has_helper_attribute(attrs, "sqlite_enum");
    let type_schema = enum_schema.as_deref().unwrap_or("public");
    // Types have a namespace of their own in each schema.
    let enum_name_scope = format!("type in {type_schema}");

    // Build the CREATE TYPE SQL at macro time as a string literal. Like the
    // migration generator (and drizzle-kit), the type name is quoted — so a
    // mixed-case name keeps its case — and schema-qualified outside
    // `public`. Column types in CREATE TABLE use the same spelling
    // (`DrizzlePostgresColumn::DDL_TYPE`).
    let variants_sql = labels
        .iter()
        .map(|label| format!("'{label}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let quote_ident = |ident: &str| format!("\"{}\"", ident.replace('"', "\"\""));
    let qualified_type_name = if type_schema == "public" {
        quote_ident(&type_name)
    } else {
        format!("{}.{}", quote_ident(type_schema), quote_ident(&type_name))
    };
    let ddl_type_literal = qualified_type_name.as_str();
    let create_type_sql = format!("CREATE TYPE {qualified_type_name} AS ENUM ({variants_sql})");
    let create_type_sql_literal = create_type_sql.as_str();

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

    let boxed_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;
            quote! {
                #name::#ident => drizzle::core::alloc::boxed::Box::new(#name::#ident)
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

    // Like SQLiteEnum: an enum with explicit discriminants or an integer
    // `#[repr]` stores its discriminant, at every PostgreSQL driver boundary.
    let repr = integer_repr(attrs);
    let is_integer_storage = repr.is_some() || has_explicit_discriminants(data);
    let integer_column = IntegerColumn::from_repr(repr.as_ref());
    let integer_sql_type = integer_column.sql_type();
    let integer_type = integer_column.rust_type();
    let integer_value = integer_column.value_variant();
    let integer_marker = integer_column.type_marker();
    let postgres_integer_ref_variants: Box<[_]> = if is_integer_storage {
        resolved
            .iter()
            .map(|(ident, value)| {
                let value = integer_column.literal(*value).ok_or_else(|| {
                    syn::Error::new_spanned(
                        ident,
                        format!(
                            "PostgresEnum discriminants must fit the {integer_sql_type} column \
                             ({integer_type}); set #[repr(i64)] for a bigint column"
                        ),
                    )
                })?;
                Ok(quote! { &#name::#ident => #value })
            })
            .collect::<syn::Result<Vec<_>>>()?
            .into_boxed_slice()
    } else {
        Box::new([])
    };

    // Wire codec (`FromSql`/`ToSql`) for the enabled PostgreSQL driver. The
    // driver is chosen here, against this crate's features: a
    // `#[cfg(feature = ...)]` emitted into the expansion would be evaluated
    // against the user's crate, which has no driver features, and drop the
    // impls that `DrizzlePostgresColumn::decode` below relies on. Paths go
    // through `drizzle::postgres::driver_types` so the expansion never names
    // `tokio_postgres`, `postgres` or `bytes` directly.
    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    let postgres_impls = {
        let pg = quote!(drizzle::postgres::driver_types);
        if is_integer_storage {
            let driver_type = integer_column.driver_type();
            quote! {
                impl<'a> #pg::FromSql<'a> for #name {
                    fn from_sql(
                        ty: &#pg::Type,
                        raw: &'a [u8],
                    ) -> ::core::result::Result<Self, drizzle::core::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let value = <#integer_type as #pg::FromSql>::from_sql(ty, raw)?;
                        <#name as ::core::convert::TryFrom<#integer_type>>::try_from(value).map_err(|_| {
                            drizzle::core::alloc::format!("Failed to parse {} from integer {}", #type_name, value).into()
                        })
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        *ty == #pg::Type::#driver_type
                    }
                }

                impl #pg::ToSql for #name {
                    fn to_sql(
                        &self,
                        ty: &#pg::Type,
                        out: &mut #pg::BytesMut,
                    ) -> ::core::result::Result<#pg::IsNull, drizzle::core::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let value: #integer_type = match self {
                            #(#postgres_integer_ref_variants,)*
                        };
                        #pg::ToSql::to_sql(&value, ty, out)
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        *ty == #pg::Type::#driver_type
                    }

                    fn to_sql_checked(
                        &self,
                        ty: &#pg::Type,
                        out: &mut #pg::BytesMut,
                    ) -> ::core::result::Result<
                        #pg::IsNull,
                        drizzle::core::alloc::boxed::Box<
                            dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send,
                        >,
                    > {
                        #pg::to_sql_checked(self, ty, out)
                    }
                }
            }
        } else {
            quote! {
                impl<'a> #pg::FromSql<'a> for #name {
                    fn from_sql(
                        _ty: &#pg::Type,
                        raw: &'a [u8],
                    ) -> ::core::result::Result<Self, drizzle::core::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let s = ::core::str::from_utf8(raw)?;
                        <#name as ::core::str::FromStr>::from_str(s).map_err(|_| {
                            drizzle::core::alloc::format!("Failed to parse {} from '{}'", #type_name, s).into()
                        })
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        ty.name().eq_ignore_ascii_case(#type_name)
                            || *ty == #pg::Type::TEXT
                            || *ty == #pg::Type::VARCHAR
                    }
                }

                impl #pg::ToSql for #name {
                    fn to_sql(
                        &self,
                        _ty: &#pg::Type,
                        out: &mut #pg::BytesMut,
                    ) -> ::core::result::Result<#pg::IsNull, drizzle::core::alloc::boxed::Box<dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let s: &str = self.into();
                        #pg::ToSql::to_sql(&s, _ty, out)?;
                        ::core::result::Result::Ok(#pg::IsNull::No)
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        ty.name().eq_ignore_ascii_case(#type_name)
                            || *ty == #pg::Type::TEXT
                            || *ty == #pg::Type::VARCHAR
                    }

                    fn to_sql_checked(
                        &self,
                        ty: &#pg::Type,
                        out: &mut #pg::BytesMut,
                    ) -> ::core::result::Result<
                        #pg::IsNull,
                        drizzle::core::alloc::boxed::Box<
                            dyn ::core::error::Error + ::core::marker::Sync + ::core::marker::Send,
                        >,
                    > {
                        #pg::to_sql_checked(self, ty, out)
                    }
                }
            }
        }
    };

    #[cfg(not(any(feature = "postgres-sync", feature = "tokio-postgres")))]
    let postgres_impls = quote! {};

    if is_text_storage && is_integer_storage {
        return Err(syn::Error::new_spanned(
            name,
            "#[postgres_enum(text)] stores the variant name; remove the integer #[repr(...)] \
             and explicit discriminants, or the `text` option",
        ));
    }
    if is_text_storage && enum_schema.is_some() {
        return Err(syn::Error::new_spanned(
            name,
            "#[postgres_enum(schema = \"...\")] requires a native PostgreSQL enum; \
             #[postgres_enum(text)] enums are stored in TEXT columns and create no type",
        ));
    }
    if is_integer_storage && enum_schema.is_some() {
        return Err(syn::Error::new_spanned(
            name,
            "#[postgres_enum(schema = \"...\")] requires a native PostgreSQL enum; \
             enums with an integer #[repr(...)] or explicit discriminants are stored \
             as plain integer columns and create no type",
        ));
    }

    // Common base: integer and string conversions, Display, FromStr, etc.
    let common_impls = quote! {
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
        // Generic implementation for integer types that aren't explicitly covered
        impl ::core::convert::TryFrom<isize> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: isize) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<usize> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: usize) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        // Generic implementation for integer types that aren't explicitly covered
        impl ::core::convert::TryFrom<i32> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: i32) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<u32> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: u32) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<i16> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: i16) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<u16> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: u16) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<i8> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: i8) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::core::convert::TryFrom<u8> for #name {
            type Error = drizzle::error::DrizzleError;

            fn try_from(value: u8) -> ::core::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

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

    // Generate DrizzlePostgresColumn impl (feature-gated on postgres driver availability)
    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    let drizzle_postgres_column_impl = if is_text_storage {
        // Text-stored enum: the variant name in a TEXT column, no type
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::Text;
                const SQL_TYPE: &'static str = "text";
                const NEEDS_CREATE_TYPE: bool = false;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| drizzle::error::DrizzleError::ConversionError(drizzle::core::alloc::format!("{error}").into()))
                }

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    let text: &'static str = self.into();
                    drizzle::postgres::values::PostgresValue::Text(drizzle::core::alloc::borrow::Cow::Borrowed(text))
                }
            }
        }
    } else if is_integer_storage {
        // Integer-stored enum: the discriminant in the repr-sized column
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::#integer_marker;
                const SQL_TYPE: &'static str = #integer_sql_type;
                const NEEDS_CREATE_TYPE: bool = false;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| drizzle::error::DrizzleError::ConversionError(drizzle::core::alloc::format!("{error}").into()))
                }

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    let integer = match self {
                        #(#postgres_integer_ref_variants,)*
                    };
                    drizzle::postgres::values::PostgresValue::#integer_value(integer)
                }
            }
        }
    } else {
        // Native enum: read via FromSql, write as Enum variant
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::Enum;
                const SQL_TYPE: &'static str = #type_name;
                const DDL_TYPE: &'static str = #ddl_type_literal;
                const NEEDS_CREATE_TYPE: bool = true;
                const SCHEMA: &'static str = #type_schema;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| drizzle::error::DrizzleError::ConversionError(drizzle::core::alloc::format!("{error}").into()))
                }

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    drizzle::postgres::values::PostgresValue::Enum(drizzle::core::alloc::boxed::Box::new(self.clone()))
                }
            }
        }
    };

    #[cfg(not(any(feature = "postgres-sync", feature = "tokio-postgres")))]
    let drizzle_postgres_column_impl = if is_text_storage {
        // Text-stored enum without driver: no decode method
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::Text;
                const SQL_TYPE: &'static str = "text";
                const NEEDS_CREATE_TYPE: bool = false;

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    let text: &'static str = self.into();
                    drizzle::postgres::values::PostgresValue::Text(drizzle::core::alloc::borrow::Cow::Borrowed(text))
                }
            }
        }
    } else if !is_integer_storage {
        // Native enum without driver: no decode method
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::Enum;
                const SQL_TYPE: &'static str = #type_name;
                const DDL_TYPE: &'static str = #ddl_type_literal;
                const NEEDS_CREATE_TYPE: bool = true;
                const SCHEMA: &'static str = #type_schema;

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    drizzle::postgres::values::PostgresValue::Enum(drizzle::core::alloc::boxed::Box::new(self.clone()))
                }
            }
        }
    } else {
        // Integer-stored enum without driver: no decode method
        quote! {
            impl drizzle::postgres::traits::DrizzlePostgresColumn for #name {
                type SQLType = drizzle::postgres::types::#integer_marker;
                const SQL_TYPE: &'static str = #integer_sql_type;
                const NEEDS_CREATE_TYPE: bool = false;

                fn encode(&self) -> drizzle::postgres::values::PostgresValue<'_> {
                    let integer = match self {
                        #(#postgres_integer_ref_variants,)*
                    };
                    drizzle::postgres::values::PostgresValue::#integer_value(integer)
                }
            }
        }
    };

    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    let postgres_row_impls = {
        quote! {
            impl drizzle::core::FromDrizzleRow<drizzle::postgres::Row> for #name {
                const COLUMN_COUNT: usize = 1;

                fn from_row_at(
                    row: &drizzle::postgres::Row,
                    offset: usize,
                ) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    <Self as drizzle::postgres::traits::DrizzlePostgresColumn>::decode(row, offset)
                }
            }

            impl drizzle::core::NullProbeRow<drizzle::postgres::Row> for #name {
                fn is_null_at(
                    row: &drizzle::postgres::Row,
                    offset: usize,
                ) -> ::core::result::Result<bool, drizzle::error::DrizzleError> {
                    let value = row
                        .try_get::<_, ::core::option::Option<#name>>(offset)
                        .map_err(|error| drizzle::error::DrizzleError::ConversionError(drizzle::core::alloc::format!("{error}").into()))?;
                    ::core::result::Result::Ok(value.is_none())
                }
            }

            impl drizzle::core::RowColumnList<drizzle::postgres::Row> for #name {
                type Columns = drizzle::core::Cons<#name, drizzle::core::Nil>;
            }
        }
    };
    #[cfg(not(any(feature = "postgres-sync", feature = "tokio-postgres")))]
    let postgres_row_impls = {
        quote! {}
    };

    #[cfg(feature = "aws-data-api")]
    let aws_data_api_row_impls = {
        let decode = if is_integer_storage {
            quote! {
                let value = <i64 as drizzle::core::FromDrizzleRow<
                    drizzle::postgres::aws_data_api::Row,
                >>::from_row_at(row, offset)?;
                <Self as ::core::convert::TryFrom<i64>>::try_from(value)
            }
        } else {
            quote! {
                let value = <drizzle::core::alloc::string::String as drizzle::core::FromDrizzleRow<
                    drizzle::postgres::aws_data_api::Row,
                >>::from_row_at(row, offset)?;
                <Self as ::core::str::FromStr>::from_str(&value)
            }
        };

        quote! {
            impl drizzle::core::FromDrizzleRow<drizzle::postgres::aws_data_api::Row> for #name {
                const COLUMN_COUNT: usize = 1;

                fn from_row_at(
                    row: &drizzle::postgres::aws_data_api::Row,
                    offset: usize,
                ) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    #decode
                }
            }

            impl drizzle::core::NullProbeRow<drizzle::postgres::aws_data_api::Row> for #name {
                fn is_null_at(
                    row: &drizzle::postgres::aws_data_api::Row,
                    offset: usize,
                ) -> ::core::result::Result<bool, drizzle::error::DrizzleError> {
                    drizzle::postgres::aws_data_api::is_null_at(row, offset)
                }
            }

            impl drizzle::core::RowColumnList<drizzle::postgres::aws_data_api::Row> for #name {
                type Columns = drizzle::core::Cons<#name, drizzle::core::Nil>;
            }
        }
    };
    #[cfg(not(feature = "aws-data-api"))]
    let aws_data_api_row_impls = quote! {};

    // Native enum impls (PostgresEnum trait, SQLEnumInfo, SQLSchema, CREATE TYPE SQL, Expr with Enum type)
    // Only generated for enums stored as a native type
    let native_enum_impls = if is_text_storage {
        // Text-stored enum: a TEXT column, no CREATE TYPE
        quote! {
            // Implement new() - returns the default variant
            impl #name {
                pub const fn new() -> Self {
                    #name::#first_variant
                }
            }

            // Snapshot DDL channel (text enums create no type).

            // Implement Expr trait for type-safe comparisons — text type
            impl<'a> drizzle::core::expr::Expr<'a, drizzle::postgres::values::PostgresValue<'a>> for #name {
                type SQLType = drizzle::postgres::types::Text;
                type Nullable = drizzle::core::expr::NonNull;
                type Aggregate = drizzle::core::expr::Scalar;
            }

            // DrizzlePostgresColumn for text-stored enum
            #drizzle_postgres_column_impl

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for #name {
                type SQLType = drizzle::postgres::types::Text;
            }

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for &#name {
                type SQLType = drizzle::postgres::types::Text;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::core::convert::TryFrom<drizzle::postgres::values::PostgresValue<'a>> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: drizzle::postgres::values::PostgresValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                    match value {
                        drizzle::postgres::values::PostgresValue::Text(cow) => <#name as ::core::str::FromStr>::from_str(cow.as_ref()),
                        _ => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("Cannot convert {:?} to {}", value, #type_name).into(),
                        )),
                    }
                }
            }
        }
    } else if is_integer_storage {
        // Integer-stored enum: a plain integer column, no CREATE TYPE needed
        quote! {
            // Implement new() - returns the default variant
            impl #name {
                pub const fn new() -> Self {
                    #name::#first_variant
                }
            }

            // Snapshot DDL channel (integer-stored enums create no type).

            // Implement Expr trait for type-safe comparisons — integer type
            impl<'a> drizzle::core::expr::Expr<'a, drizzle::postgres::values::PostgresValue<'a>> for #name {
                type SQLType = drizzle::postgres::types::#integer_marker;
                type Nullable = drizzle::core::expr::NonNull;
                type Aggregate = drizzle::core::expr::Scalar;
            }

            // DrizzlePostgresColumn for integer-stored enum
            #drizzle_postgres_column_impl

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for #name {
                type SQLType = drizzle::postgres::types::#integer_marker;
            }

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for &#name {
                type SQLType = drizzle::postgres::types::#integer_marker;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::core::convert::TryFrom<drizzle::postgres::values::PostgresValue<'a>> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: drizzle::postgres::values::PostgresValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                    match value {
                        drizzle::postgres::values::PostgresValue::Smallint(i) => <#name as ::core::convert::TryFrom<i16>>::try_from(i),
                        drizzle::postgres::values::PostgresValue::Integer(i) => <#name as ::core::convert::TryFrom<i32>>::try_from(i),
                        drizzle::postgres::values::PostgresValue::Bigint(i) => <#name as ::core::convert::TryFrom<i64>>::try_from(i),
                        _ => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("Cannot convert {:?} to {}", value, #type_name).into(),
                        )),
                    }
                }
            }
        }
    } else {
        quote! {
            // Implement PostgresEnum trait for native PostgreSQL enum support
            impl drizzle::postgres::traits::PostgresEnum for #name {
                fn enum_type_name(&self) -> &'static str {
                    #type_name
                }

                fn as_enum(&self) -> &dyn drizzle::postgres::traits::PostgresEnum {
                    self
                }

                fn variant_name(&self) -> &'static str {
                    match self {
                        #(#to_str_variants,)*
                    }
                }

                fn into_boxed(&self) -> drizzle::core::alloc::boxed::Box<dyn drizzle::postgres::traits::PostgresEnum> {
                    match self {
                        #(#boxed_variants,)*
                    }
                }

                fn try_from_str(value: &str) -> ::core::result::Result<Self, drizzle::error::DrizzleError> {
                    Self::try_from(value)
                }
            }

            // Implement SQLEnumInfo trait for schema integration
            impl drizzle::core::SQLEnumInfo for #name {
                fn name(&self) -> &'static str {
                    #type_name
                }

                fn schema(&self) -> ::core::option::Option<&'static str> {
                    ::core::option::Option::Some(#type_schema)
                }

                fn create_type_sql(&self) -> drizzle::core::alloc::string::String {
                    // Reuse the compile-time const SQL instead of rebuilding at runtime
                    drizzle::core::alloc::string::String::from(<#name as drizzle::core::SQLSchema<'_, drizzle::postgres::common::PostgresSchemaType, drizzle::postgres::values::PostgresValue<'_>>>::SQL)
                }

                fn variants(&self) -> &'static [&'static str] {
                    &[#(#labels),*]
                }
            }

            // Implement SQLSchema trait for schema integration
            impl<'a> drizzle::core::SQLSchema<'a, drizzle::postgres::common::PostgresSchemaType, drizzle::postgres::values::PostgresValue<'a>> for #name {
                const NAME: &'static str = #type_name;
                const TYPE: drizzle::postgres::common::PostgresSchemaType = {
                    #[allow(non_upper_case_globals)]
                    static ENUM_INSTANCE: #name = #name::#first_variant;
                    drizzle::postgres::common::PostgresSchemaType::Enum(&ENUM_INSTANCE)
                };
                const SQL: &'static str = #create_type_sql_literal;
                const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> =
                    ::core::option::Option::Some((#enum_name_scope, #type_name));
            }

            // Implement new() for schema integration - returns the default variant
            impl #name {
                /// Creates a new instance of this enum with its default variant.
                /// Used by PostgresSchema for schema initialization.
                pub const fn new() -> Self {
                    #name::#first_variant
                }
            }

            // Implement Expr trait for type-safe comparisons — native enum type
            impl<'a> drizzle::core::expr::Expr<'a, drizzle::postgres::values::PostgresValue<'a>> for #name {
                type SQLType = drizzle::postgres::types::Enum;
                type Nullable = drizzle::core::expr::NonNull;
                type Aggregate = drizzle::core::expr::Scalar;
            }

            // DrizzlePostgresColumn for native enum
            #drizzle_postgres_column_impl

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for #name {
                type SQLType = drizzle::postgres::types::Enum;
            }

            impl drizzle::core::ValueTypeForDialect<drizzle::core::dialect::PostgresDialect> for &#name {
                type SQLType = drizzle::postgres::types::Enum;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::core::convert::TryFrom<drizzle::postgres::values::PostgresValue<'a>> for #name {
                type Error = drizzle::error::DrizzleError;

                fn try_from(value: drizzle::postgres::values::PostgresValue<'a>) -> ::core::result::Result<Self, Self::Error> {
                    match value {
                        drizzle::postgres::values::PostgresValue::Text(cow) => <#name as ::core::str::FromStr>::from_str(cow.as_ref()),
                        drizzle::postgres::values::PostgresValue::Enum(boxed) => {
                            <#name as ::core::str::FromStr>::from_str(boxed.variant_name())
                        }
                        _ => ::core::result::Result::Err(drizzle::error::DrizzleError::ConversionError(
                            drizzle::core::alloc::format!("Cannot convert {:?} to {}", value, #type_name).into(),
                        )),
                    }
                }
            }
        }
    };

    // ToSQL implementation (delegates to From)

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

    // Dialect-neutral impls, emitted by one enum derive only (see
    // `has_helper_attribute`).
    let shared_impls = if emits_shared_impls {
        quote! {
            #common_impls
            #enum_variants_impl

            impl drizzle::core::SchemaItemTables for #name {
                type Tables = drizzle::core::Nil;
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
        #postgres_impls
        #native_enum_impls

        // ToSQL implementation (delegates to From)
        impl<'a> drizzle::core::ToSQL<'a, drizzle::postgres::values::PostgresValue<'a>> for #name {
            fn to_sql(&self) -> drizzle::core::SQL<'a, drizzle::postgres::values::PostgresValue<'a>> {
                let owned = <#name as drizzle::postgres::traits::DrizzlePostgresColumn>::encode(self).into_owned();
                let value: drizzle::postgres::values::PostgresValue<'a> = owned.into();
                value.into()
            }
        }

        #postgres_row_impls
        #aws_data_api_row_impls
    })
}
