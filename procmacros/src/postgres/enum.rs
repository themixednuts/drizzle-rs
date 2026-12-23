use crate::common::enum_utils::{
    has_explicit_discriminants, has_helper_attribute, integer_repr, resolve_discriminants,
};
use crate::paths::{core as core_paths, postgres as postgres_paths};
use proc_macro2::TokenStream;
use quote::quote;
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
    // Get paths for fully-qualified types
    let _sql = core_paths::sql();
    let sql_schema = core_paths::sql_schema();
    let sql_enum_info = core_paths::sql_enum_info();
    let schema_item_tables = core_paths::schema_item_tables();
    let type_set_nil = core_paths::type_set_nil();
    let type_set_cons = core_paths::type_set_cons();
    let row_column_list = core_paths::row_column_list();
    let drizzle_error = core_paths::drizzle_error();
    let postgres_value = postgres_paths::postgres_value();
    let postgres_schema_type = postgres_paths::postgres_schema_type();
    let value_type_for_dialect = core_paths::value_type_for_dialect();
    let postgres_dialect = core_paths::postgres_dialect();
    let core_expr = core_paths::expr();
    let postgres_types = postgres_paths::types();
    let postgres_enum_trait = postgres_paths::postgres_enum_trait();
    let postgres_row = postgres_paths::row();

    let Some(first_variant) = data.variants.first().map(|v| &v.ident) else {
        return Err(syn::Error::new_spanned(
            name,
            "#[derive(PostgresEnum)] requires at least one variant",
        ));
    };
    let variant_idents: Vec<_> = data.variants.iter().map(|v| &v.ident).collect();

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
    let variants_sql = variant_idents
        .iter()
        .map(|v| format!("'{}'", v.to_string().replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ");
    let quote_ident = |ident: &str| format!("\"{}\"", ident.replace('"', "\"\""));
    let qualified_type_name = if type_schema == "public" {
        quote_ident(&name.to_string())
    } else {
        format!(
            "{}.{}",
            quote_ident(type_schema),
            quote_ident(&name.to_string())
        )
    };
    let ddl_type_literal = qualified_type_name.as_str();
    let create_type_sql = format!("CREATE TYPE {qualified_type_name} AS ENUM ({variants_sql})");
    let create_type_sql_literal = create_type_sql.as_str();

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

    let boxed_variants: Box<_> = data
        .variants
        .iter()
        .map(|variant| {
            let ident = &variant.ident;
            quote! {
                #name::#ident => ::std::boxed::Box::new(#name::#ident)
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
        let name_str = name.to_string();
        if is_integer_storage {
            let driver_type = integer_column.driver_type();
            quote! {
                impl<'a> #pg::FromSql<'a> for #name {
                    fn from_sql(
                        ty: &#pg::Type,
                        raw: &'a [u8],
                    ) -> ::std::result::Result<Self, ::std::boxed::Box<dyn ::std::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let value = <#integer_type as #pg::FromSql>::from_sql(ty, raw)?;
                        <#name as ::std::convert::TryFrom<#integer_type>>::try_from(value).map_err(|_| {
                            ::std::format!("Failed to parse {} from integer {}", #name_str, value).into()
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
                    ) -> ::std::result::Result<#pg::IsNull, ::std::boxed::Box<dyn ::std::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let value: #integer_type = match self {
                            #(#postgres_integer_ref_variants,)*
                        };
                        #pg::ToSql::to_sql(&value, ty, out)
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        *ty == #pg::Type::#driver_type
                    }

                    #pg::to_sql_checked!();
                }
            }
        } else {
            quote! {
                impl<'a> #pg::FromSql<'a> for #name {
                    fn from_sql(
                        _ty: &#pg::Type,
                        raw: &'a [u8],
                    ) -> ::std::result::Result<Self, ::std::boxed::Box<dyn ::std::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let s = ::std::str::from_utf8(raw)?;
                        <#name as ::std::str::FromStr>::from_str(s).map_err(|_| {
                            ::std::format!("Failed to parse {} from '{}'", #name_str, s).into()
                        })
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        ty.name().eq_ignore_ascii_case(#name_str)
                            || *ty == #pg::Type::TEXT
                            || *ty == #pg::Type::VARCHAR
                    }
                }

                impl #pg::ToSql for #name {
                    fn to_sql(
                        &self,
                        _ty: &#pg::Type,
                        out: &mut #pg::BytesMut,
                    ) -> ::std::result::Result<#pg::IsNull, ::std::boxed::Box<dyn ::std::error::Error + ::core::marker::Sync + ::core::marker::Send>> {
                        let s: &str = self.into();
                        #pg::ToSql::to_sql(&s, _ty, out)?;
                        ::std::result::Result::Ok(#pg::IsNull::No)
                    }

                    fn accepts(ty: &#pg::Type) -> bool {
                        ty.name().eq_ignore_ascii_case(#name_str)
                            || *ty == #pg::Type::TEXT
                            || *ty == #pg::Type::VARCHAR
                    }

                    #pg::to_sql_checked!();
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
    let drizzle_postgres_column = postgres_paths::drizzle_postgres_column();
    let postgres_item_ddl = crate::paths::ddl::postgres::postgres_item_ddl();

    // Common base: integer and string conversions, Display, FromStr, etc.
    let common_impls = quote! {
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
        // Generic implementation for integer types that aren't explicitly covered
        impl ::std::convert::TryFrom<isize> for #name {
            type Error = #drizzle_error;

            fn try_from(value: isize) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<usize> for #name {
            type Error = #drizzle_error;

            fn try_from(value: usize) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        // Generic implementation for integer types that aren't explicitly covered
        impl ::std::convert::TryFrom<i32> for #name {
            type Error = #drizzle_error;

            fn try_from(value: i32) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<u32> for #name {
            type Error = #drizzle_error;

            fn try_from(value: u32) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<i16> for #name {
            type Error = #drizzle_error;

            fn try_from(value: i16) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<u16> for #name {
            type Error = #drizzle_error;

            fn try_from(value: u16) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<i8> for #name {
            type Error = #drizzle_error;

            fn try_from(value: i8) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

        impl ::std::convert::TryFrom<u8> for #name {
            type Error = #drizzle_error;

            fn try_from(value: u8) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from(value as i64)
            }
        }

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

    // Generate DrizzlePostgresColumn impl (feature-gated on postgres driver availability)
    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    let drizzle_postgres_column_impl = if is_text_storage {
        // Text-stored enum: the variant name in a TEXT column, no type
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::Text;
                const SQL_TYPE: &'static str = "text";
                const NEEDS_CREATE_TYPE: bool = false;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::std::result::Result<Self, #drizzle_error> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| #drizzle_error::ConversionError(error.to_string().into()))
                }

                fn encode(&self) -> #postgres_value<'_> {
                    let text: &'static str = self.into();
                    #postgres_value::Text(::std::borrow::Cow::Borrowed(text))
                }
            }
        }
    } else if is_integer_storage {
        // Integer-stored enum: the discriminant in the repr-sized column
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::#integer_marker;
                const SQL_TYPE: &'static str = #integer_sql_type;
                const NEEDS_CREATE_TYPE: bool = false;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::std::result::Result<Self, #drizzle_error> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| #drizzle_error::ConversionError(error.to_string().into()))
                }

                fn encode(&self) -> #postgres_value<'_> {
                    let integer = match self {
                        #(#postgres_integer_ref_variants,)*
                    };
                    #postgres_value::#integer_value(integer)
                }
            }
        }
    } else {
        // Native enum: read via FromSql, write as Enum variant
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::Enum;
                const SQL_TYPE: &'static str = stringify!(#name);
                const DDL_TYPE: &'static str = #ddl_type_literal;
                const NEEDS_CREATE_TYPE: bool = true;
                const SCHEMA: &'static str = #type_schema;

                fn decode(row: &drizzle::postgres::Row, idx: usize) -> ::std::result::Result<Self, #drizzle_error> {
                    row.try_get::<_, #name>(idx)
                        .map_err(|error| #drizzle_error::ConversionError(error.to_string().into()))
                }

                fn encode(&self) -> #postgres_value<'_> {
                    #postgres_value::Enum(::std::boxed::Box::new(self.clone()))
                }
            }
        }
    };

    #[cfg(not(any(feature = "postgres-sync", feature = "tokio-postgres")))]
    let drizzle_postgres_column_impl = if is_text_storage {
        // Text-stored enum without driver: no decode method
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::Text;
                const SQL_TYPE: &'static str = "text";
                const NEEDS_CREATE_TYPE: bool = false;

                fn encode(&self) -> #postgres_value<'_> {
                    let text: &'static str = self.into();
                    #postgres_value::Text(::std::borrow::Cow::Borrowed(text))
                }
            }
        }
    } else if !is_integer_storage {
        // Native enum without driver: no decode method
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::Enum;
                const SQL_TYPE: &'static str = stringify!(#name);
                const DDL_TYPE: &'static str = #ddl_type_literal;
                const NEEDS_CREATE_TYPE: bool = true;
                const SCHEMA: &'static str = #type_schema;

                fn encode(&self) -> #postgres_value<'_> {
                    #postgres_value::Enum(::std::boxed::Box::new(self.clone()))
                }
            }
        }
    } else {
        // Integer-stored enum without driver: no decode method
        quote! {
            impl #drizzle_postgres_column for #name {
                type SQLType = #postgres_types::#integer_marker;
                const SQL_TYPE: &'static str = #integer_sql_type;
                const NEEDS_CREATE_TYPE: bool = false;

                fn encode(&self) -> #postgres_value<'_> {
                    let integer = match self {
                        #(#postgres_integer_ref_variants,)*
                    };
                    #postgres_value::#integer_value(integer)
                }
            }
        }
    };

    #[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
    let postgres_row_impls = {
        quote! {
            impl drizzle::core::FromDrizzleRow<#postgres_row> for #name {
                const COLUMN_COUNT: usize = 1;

                fn from_row_at(
                    row: &#postgres_row,
                    offset: usize,
                ) -> ::std::result::Result<Self, #drizzle_error> {
                    <Self as #drizzle_postgres_column>::decode(row, offset)
                }
            }

            impl drizzle::core::NullProbeRow<#postgres_row> for #name {
                fn is_null_at(
                    row: &#postgres_row,
                    offset: usize,
                ) -> ::std::result::Result<bool, #drizzle_error> {
                    let value = row
                        .try_get::<_, ::std::option::Option<#name>>(offset)
                        .map_err(|error| #drizzle_error::ConversionError(error.to_string().into()))?;
                    ::std::result::Result::Ok(value.is_none())
                }
            }

            impl #row_column_list<#postgres_row> for #name {
                type Columns = #type_set_cons<#name, #type_set_nil>;
            }
        }
    };
    #[cfg(not(any(feature = "postgres-sync", feature = "tokio-postgres")))]
    let postgres_row_impls = {
        let _ = (&postgres_row, &row_column_list, &type_set_cons);
        quote! {}
    };

    #[cfg(feature = "aws-data-api")]
    let aws_data_api_row_impls = {
        let decode = if is_integer_storage {
            quote! {
                let value = <i64 as drizzle::core::FromDrizzleRow<
                    drizzle::postgres::aws_data_api::Row,
                >>::from_row_at(row, offset)?;
                <Self as ::std::convert::TryFrom<i64>>::try_from(value)
            }
        } else {
            quote! {
                let value = <::std::string::String as drizzle::core::FromDrizzleRow<
                    drizzle::postgres::aws_data_api::Row,
                >>::from_row_at(row, offset)?;
                <Self as ::std::str::FromStr>::from_str(&value)
            }
        };

        quote! {
            impl drizzle::core::FromDrizzleRow<drizzle::postgres::aws_data_api::Row> for #name {
                const COLUMN_COUNT: usize = 1;

                fn from_row_at(
                    row: &drizzle::postgres::aws_data_api::Row,
                    offset: usize,
                ) -> ::std::result::Result<Self, #drizzle_error> {
                    #decode
                }
            }

            impl drizzle::core::NullProbeRow<drizzle::postgres::aws_data_api::Row> for #name {
                fn is_null_at(
                    row: &drizzle::postgres::aws_data_api::Row,
                    offset: usize,
                ) -> ::std::result::Result<bool, #drizzle_error> {
                    drizzle::postgres::aws_data_api::is_null_at(row, offset)
                }
            }

            impl #row_column_list<drizzle::postgres::aws_data_api::Row> for #name {
                type Columns = #type_set_cons<#name, #type_set_nil>;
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
            impl #postgres_item_ddl for #name {}

            // Implement Expr trait for type-safe comparisons — text type
            impl<'a> #core_expr::Expr<'a, #postgres_value<'a>> for #name {
                type SQLType = #postgres_types::Text;
                type Nullable = #core_expr::NonNull;
                type Aggregate = #core_expr::Scalar;
            }

            // DrizzlePostgresColumn for text-stored enum
            #drizzle_postgres_column_impl

            impl #value_type_for_dialect<#postgres_dialect> for #name {
                type SQLType = #postgres_types::Text;
            }

            impl #value_type_for_dialect<#postgres_dialect> for &#name {
                type SQLType = #postgres_types::Text;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::std::convert::TryFrom<#postgres_value<'a>> for #name {
                type Error = #drizzle_error;

                fn try_from(value: #postgres_value<'a>) -> ::std::result::Result<Self, Self::Error> {
                    match value {
                        #postgres_value::Text(cow) => <#name as ::std::str::FromStr>::from_str(cow.as_ref()),
                        _ => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("Cannot convert {:?} to {}", value, stringify!(#name)).into(),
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
            impl #postgres_item_ddl for #name {}

            // Implement Expr trait for type-safe comparisons — integer type
            impl<'a> #core_expr::Expr<'a, #postgres_value<'a>> for #name {
                type SQLType = #postgres_types::#integer_marker;
                type Nullable = #core_expr::NonNull;
                type Aggregate = #core_expr::Scalar;
            }

            // DrizzlePostgresColumn for integer-stored enum
            #drizzle_postgres_column_impl

            impl #value_type_for_dialect<#postgres_dialect> for #name {
                type SQLType = #postgres_types::#integer_marker;
            }

            impl #value_type_for_dialect<#postgres_dialect> for &#name {
                type SQLType = #postgres_types::#integer_marker;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::std::convert::TryFrom<#postgres_value<'a>> for #name {
                type Error = #drizzle_error;

                fn try_from(value: #postgres_value<'a>) -> ::std::result::Result<Self, Self::Error> {
                    match value {
                        #postgres_value::Smallint(i) => <#name as ::std::convert::TryFrom<i16>>::try_from(i),
                        #postgres_value::Integer(i) => <#name as ::std::convert::TryFrom<i32>>::try_from(i),
                        #postgres_value::Bigint(i) => <#name as ::std::convert::TryFrom<i64>>::try_from(i),
                        _ => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("Cannot convert {:?} to {}", value, stringify!(#name)).into(),
                        )),
                    }
                }
            }
        }
    } else {
        quote! {
            // Implement PostgresEnum trait for native PostgreSQL enum support
            impl #postgres_enum_trait for #name {
                fn enum_type_name(&self) -> &'static str {
                    stringify!(#name)
                }

                fn as_enum(&self) -> &dyn #postgres_enum_trait {
                    self
                }

                fn variant_name(&self) -> &'static str {
                    match self {
                        #(#to_str_variants,)*
                    }
                }

                fn into_boxed(&self) -> ::std::boxed::Box<dyn #postgres_enum_trait> {
                    match self {
                        #(#boxed_variants,)*
                    }
                }

                fn try_from_str(value: &str) -> ::std::result::Result<Self, #drizzle_error> {
                    Self::try_from(value)
                }
            }

            // Implement SQLEnumInfo trait for schema integration
            impl #sql_enum_info for #name {
                fn name(&self) -> &'static str {
                    stringify!(#name)
                }

                fn create_type_sql(&self) -> ::std::string::String {
                    // Reuse the compile-time const SQL instead of rebuilding at runtime
                    <#name as #sql_schema<'_, #postgres_schema_type, #postgres_value<'_>>>::SQL.to_string()
                }

                fn variants(&self) -> &'static [&'static str] {
                    &[#(stringify!(#variant_idents),)*]
                }
            }

            // Implement SQLSchema trait for schema integration
            impl<'a> #sql_schema<'a, #postgres_schema_type, #postgres_value<'a>> for #name {
                const NAME: &'static str = stringify!(#name);
                const TYPE: #postgres_schema_type = {
                    #[allow(non_upper_case_globals)]
                    static ENUM_INSTANCE: #name = #name::#first_variant;
                    #postgres_schema_type::Enum(&ENUM_INSTANCE)
                };
                const SQL: &'static str = #create_type_sql_literal;
                const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> =
                    ::core::option::Option::Some((#enum_name_scope, stringify!(#name)));
            }

            // Snapshot DDL channel: carries the enum's schema into
            // `PostgresSchema::to_snapshot()`.
            impl #postgres_item_ddl for #name {
                const ENUM_SCHEMA: &'static str = #type_schema;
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
            impl<'a> #core_expr::Expr<'a, #postgres_value<'a>> for #name {
                type SQLType = #postgres_types::Enum;
                type Nullable = #core_expr::NonNull;
                type Aggregate = #core_expr::Scalar;
            }

            // DrizzlePostgresColumn for native enum
            #drizzle_postgres_column_impl

            impl #value_type_for_dialect<#postgres_dialect> for #name {
                type SQLType = #postgres_types::Enum;
            }

            impl #value_type_for_dialect<#postgres_dialect> for &#name {
                type SQLType = #postgres_types::Enum;
            }

            // TryFrom<PostgresValue> for the enum (read path)
            impl<'a> ::std::convert::TryFrom<#postgres_value<'a>> for #name {
                type Error = #drizzle_error;

                fn try_from(value: #postgres_value<'a>) -> ::std::result::Result<Self, Self::Error> {
                    match value {
                        #postgres_value::Text(cow) => <#name as ::std::str::FromStr>::from_str(cow.as_ref()),
                        #postgres_value::Enum(boxed) => {
                            <#name as ::std::str::FromStr>::from_str(boxed.variant_name())
                        }
                        _ => ::std::result::Result::Err(#drizzle_error::ConversionError(
                            ::std::format!("Cannot convert {:?} to {}", value, stringify!(#name)).into(),
                        )),
                    }
                }
            }
        }
    };

    // ToSQL implementation (delegates to From)
    let to_sql_trait = core_paths::to_sql_trait();
    let sql_path = core_paths::sql();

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

    // Dialect-neutral impls, emitted by one enum derive only (see
    // `has_helper_attribute`).
    let shared_impls = if emits_shared_impls {
        quote! {
            #common_impls
            #enum_variants_impl

            impl #schema_item_tables for #name {
                type Tables = #type_set_nil;
            }

            impl #core_expr::ExprSources for #name {
                type Sources = ();
            }

            impl #core_expr::HasAggStatus for #name {
                type Status = #core_expr::AllScalar;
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
        impl<'a> #to_sql_trait<'a, #postgres_value<'a>> for #name {
            fn to_sql(&self) -> #sql_path<'a, #postgres_value<'a>> {
                let owned = <#name as #drizzle_postgres_column>::encode(self).into_owned();
                let value: #postgres_value<'a> = owned.into();
                value.into()
            }
        }

        #postgres_row_impls
        #aws_data_api_row_impls
    })
}
