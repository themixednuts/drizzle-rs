use super::context::MacroContext;
use crate::common::column_types::column_type;
use crate::common::{
    generate_arithmetic_ops, generate_expr_impl, postgres_column_type_is_numeric,
    rust_type_to_nullability,
};
use crate::paths::core as core_paths;
use crate::paths::postgres as postgres_paths;
use crate::postgres::field::{FieldInfo, IdentityMode, PostgreSQLType};
use heck::ToUpperCamelCase;
use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote};
use syn::Result;

/// Generate a const that references the original marker tokens from the attribute.
///
/// This creates a hidden const that uses the exact tokens from `#[column(PRIMARY, UNIQUE)]`,
/// enabling rust-analyzer to resolve them and provide hover documentation.
fn generate_marker_const(info: &FieldInfo, _zst_ident: &TokenStream) -> TokenStream {
    if info.marker_exprs.is_empty() {
        return TokenStream::new();
    }

    let field_name = info.ident.to_string().to_uppercase();
    let marker_const_name = format_ident!("_ATTR_MARKERS_{}", field_name);
    let markers = &info.marker_exprs;

    quote! {
        /// Hidden const that references the original attribute markers.
        /// This enables IDE hover documentation for `#[column(...)]` attributes.
        #[doc(hidden)]
        #[allow(dead_code, non_upper_case_globals)]
        const #marker_const_name: () = {
            #( let _ = #markers; )*
        };
    }
}

pub(super) fn generate_custom_comparison_operand_impls(
    field_info: &FieldInfo,
    zst_ident: &impl ToTokens,
    postgres_value: &TokenStream,
) -> TokenStream {
    if !field_info.is_custom_type {
        return TokenStream::new();
    }

    let value_type = &field_info.base_type;
    let drizzle_postgres_column = postgres_paths::drizzle_postgres_column();

    quote! {
        impl<'a> drizzle::core::expr::ComparisonOperand<'a, #postgres_value<'a>, #zst_ident> for #value_type {
            type SQLType = <#value_type as #drizzle_postgres_column>::SQLType;
            type Nullable = drizzle::core::expr::NonNull;
            type Aggregate = drizzle::core::expr::Scalar;
            type Sources = ();

            fn into_comparison_sql(self) -> drizzle::core::SQL<'a, #postgres_value<'a>> {
                let value: #postgres_value<'a> =
                    <#value_type as #drizzle_postgres_column>::encode_owned(self).into();
                drizzle::core::SQL::param(value)
            }
        }

        impl<'a, 'value> drizzle::core::expr::ComparisonOperand<'a, #postgres_value<'a>, #zst_ident> for &'value #value_type {
            type SQLType = <#value_type as #drizzle_postgres_column>::SQLType;
            type Nullable = drizzle::core::expr::NonNull;
            type Aggregate = drizzle::core::expr::Scalar;
            type Sources = ();

            fn into_comparison_sql(self) -> drizzle::core::SQL<'a, #postgres_value<'a>> {
                let value: #postgres_value<'a> =
                    <#value_type as #drizzle_postgres_column>::encode(self).into_owned().into();
                drizzle::core::SQL::param(value)
            }
        }

    }
}

/// Generate each column type's implementations and return the path to each
/// column type. The types themselves are defined in the table's column
/// module (see [`crate::common::column_types`]).
pub fn generate_column_definitions(ctx: &MacroContext) -> Result<(TokenStream, Vec<TokenStream>)> {
    let mut all_column_code = TokenStream::new();
    let mut column_zst_idents = Vec::new();
    let MacroContext {
        struct_ident,
        field_infos,
        ..
    } = ctx;
    let no_foreign_key = core_paths::no_foreign_key();
    let column_of = core_paths::column_of();
    let column_not_null = core_paths::column_not_null();
    let column_value_type = core_paths::column_value_type();
    let expr_value_type = core_paths::expr_value_type();
    let into_select_target = core_paths::into_select_target();
    let select_cols = core_paths::select_cols();

    for field_info in *field_infos {
        let field_pascal_case = field_info.ident.to_string().to_upper_camel_case();
        let zst_ident = column_type(struct_ident, &field_info.ident);
        column_zst_idents.push(zst_ident.clone());

        let rust_type = &field_info.field_type;
        let value_type = &field_info.base_type;
        let (
            _is_primary,
            _is_not_null,
            _is_unique,
            _is_serial,
            _is_bigserial,
            is_generated_identity,
            is_identity_always,
            has_default,
        ) = (
            field_info.is_primary(),
            !field_info.is_nullable,
            field_info.is_unique(),
            matches!(
                field_info.column_type,
                PostgreSQLType::Smallserial | PostgreSQLType::Serial
            ),
            matches!(field_info.column_type, PostgreSQLType::Bigserial),
            field_info.is_generated_identity,
            !matches!(field_info.identity_mode, Some(IdentityMode::ByDefault)),
            field_info.has_default || field_info.default_fn.is_some(),
        );

        // Only DEFAULT_FN generates an application-side value.
        let default_const = quote! { None };

        let default_fn_body = field_info.default_fn.as_ref().map_or_else(
            || quote! { None::<fn() -> Self::Type> },
            |func| {
                if !field_info.is_json_payload() {
                    quote! { Some(#func) }
                } else if field_info.is_nullable {
                    quote! {
                        Some(|| ::std::option::Option::map((#func)(), drizzle::core::Json))
                    }
                } else {
                    quote! { Some(|| drizzle::core::Json((#func)())) }
                }
            },
        );
        // JSON payload columns report `Json<Payload>` as their value type:
        // that is what they bind and decode through, and it lets a JSON
        // column be selected on its own without any impl on the payload.
        // `serde_json::Value` columns keep `Value`, which drizzle supports
        // natively.
        let decoded_value_type = if field_info.is_json_payload() {
            field_info.json_value_type()
        } else {
            quote! { #rust_type }
        };
        let decoded_or_null = if field_info.is_nullable {
            decoded_value_type.clone()
        } else {
            quote! { ::core::option::Option<#decoded_value_type> }
        };

        let name = field_info.column_name.clone();
        let col_type = field_info.sql_type_expr();
        let sql = field_info.sql_definition_expr();

        // Generate direct From implementations for all enum fields
        // Custom types (is_custom_type) already have these impls from their enum derive
        let enum_impl = if field_info.is_custom_type || field_info.is_pgenum {
            quote! {}
        } else if field_info.is_enum {
            let (conversion, reference_conversion) = match field_info.column_type {
                PostgreSQLType::Smallint | PostgreSQLType::Smallserial => (
                    quote! {
                        let smallint: i16 = value.into();
                        PostgresValue::Smallint(smallint)
                    },
                    quote! {
                        let smallint: i16 = value.into();
                        PostgresValue::Smallint(smallint)
                    },
                ),
                PostgreSQLType::Integer | PostgreSQLType::Serial => (
                    quote! {
                        let integer: i32 = value.into();
                        PostgresValue::Integer(integer)
                    },
                    quote! {
                        let integer: i32 = value.into();
                        PostgresValue::Integer(integer)
                    },
                ),
                PostgreSQLType::Bigint | PostgreSQLType::Bigserial => (
                    quote! {
                        let bigint: i64 = value.into();
                        PostgresValue::Bigint(bigint)
                    },
                    quote! {
                        let bigint: i64 = value.into();
                        PostgresValue::Bigint(bigint)
                    },
                ),
                PostgreSQLType::Text | PostgreSQLType::Varchar | PostgreSQLType::Char => (
                    quote! {
                        let text: &str = value.into();
                        PostgresValue::Text(::std::borrow::Cow::Borrowed(text))
                    },
                    quote! {
                        let text: &str = value.into();
                        PostgresValue::Text(::std::borrow::Cow::Borrowed(text))
                    },
                ),
                PostgreSQLType::Enum(_) => (
                    quote! {
                        PostgresValue::Enum(Box::new(value))
                    },
                    quote! {
                        PostgresValue::Enum(Box::new((*value).clone()))
                    },
                ),
                _ => {
                    return Err(syn::Error::new_spanned(
                        &field_info.ident,
                        "PostgreSQL enum fields must use `#[column(enum)]` with a type deriving `PostgresEnum`.\n\
                         Native enum storage is used by default; explicit discriminants or an integer `#[repr]` on the enum store an integer.",
                    ));
                }
            };

            let value_type = &field_info.field_type;

            quote! {
                // Generate From implementations for enum values
                impl<'a> ::std::convert::From<#value_type> for PostgresValue<'a> {
                    fn from(value: #value_type) -> Self {
                        #conversion
                    }
                }

                impl<'a> ::std::convert::From<&'a #value_type> for PostgresValue<'a> {
                    fn from(value: &'a #value_type) -> Self {
                        #reference_conversion
                    }
                }

                impl<'a> ToSQL<'a, PostgresValue<'a>> for #value_type {
                    fn to_sql(&self) -> SQL<'a, PostgresValue<'a>> {
                        let value = self.clone();
                        #conversion.into()
                    }
                }
            }
        } else {
            quote! {}
        };

        let mut foreign_key_types = Vec::new();
        if field_info.foreign_key.is_some() {
            let fk_ident = format_ident!("__Fk_{}_{}", struct_ident, field_pascal_case);
            foreign_key_types.push(quote! { #fk_ident });
        }
        for (fk_idx, fk) in ctx.attrs.composite_foreign_keys.iter().enumerate() {
            if fk.source_columns.iter().any(|src| src == &field_info.ident) {
                let fk_ident = format_ident!("__FkComposite_{}_{}", struct_ident, fk_idx);
                foreign_key_types.push(quote! { #fk_ident });
            }
        }
        let foreign_keys_type = if foreign_key_types.is_empty() {
            quote! { (#no_foreign_key,) }
        } else {
            quote! { (#(#foreign_key_types,)*) }
        };

        // Direct const expressions - no runtime builder types needed
        let is_primary = field_info.is_primary();
        let is_not_null = !field_info.is_nullable;
        let is_unique = field_info.is_unique();

        // Compute SQL type and nullability markers for type-safe expressions
        let sql_type_marker = field_info.sql_type_marker();
        let sql_nullable_marker = rust_type_to_nullability(rust_type);

        // Only Serial/Bigserial columns have is_serial/is_bigserial fields - others are always false
        let (is_serial_expr, is_bigserial_expr) = match &field_info.column_type {
            // Smallserial and Serial are serial-like but not bigserial
            PostgreSQLType::Smallserial | PostgreSQLType::Serial => {
                (quote! { true }, quote! { false })
            }
            PostgreSQLType::Bigserial => (
                quote! { true }, // Bigserial is also serial (semantically)
                quote! { true }, // Bigserial is bigserial
            ),
            _ => (
                quote! { false }, // Other types are not serial
                quote! { false }, // Other types are not bigserial
            ),
        };

        // Generate marker const using original tokens for IDE documentation
        let marker_const = generate_marker_const(field_info, &zst_ident);

        // Generate Expr trait implementation for type-safe expressions
        let postgres_value = postgres_paths::postgres_value();
        let expr_impl = generate_expr_impl(
            &zst_ident,
            &postgres_value,
            &sql_type_marker,
            &sql_nullable_marker,
        );
        let custom_comparison_operand_impls =
            generate_custom_comparison_operand_impls(field_info, &zst_ident, &postgres_value);

        // Generate arithmetic operators for numeric columns
        let arithmetic_ops = if !field_info.is_enum
            && !field_info.is_pgenum
            && field_info.dimensions.is_none()
            && postgres_column_type_is_numeric(&field_info.column_type)
        {
            generate_arithmetic_ops(
                &zst_ident,
                postgres_value,
                sql_type_marker,
                sql_nullable_marker,
            )
        } else {
            quote! {}
        };

        let column_not_null_impl = if !field_info.is_nullable || field_info.is_primary() {
            quote! {
                impl #column_not_null for #zst_ident {}
            }
        } else {
            quote! {}
        };
        let insert_column_impl = (field_info.generated_column.is_none()
            && !matches!(field_info.identity_mode, Some(IdentityMode::Always)))
        .then(|| crate::common::insert_select::generate_column_impl(&zst_ident, struct_ident));
        let column_scope_impl =
            crate::common::insert_select::generate_column_scope_impl(&zst_ident, struct_ident);

        // Grouping by a table's sole primary key determines the whole row
        // (SQL:1999), so it groups the table and any of its columns may be
        // selected. A member of a composite key groups only itself.
        let grouped_ty = if field_info.constraint.is_inline_primary() {
            quote! { drizzle::core::GroupedBy<drizzle::core::Cons<#struct_ident, drizzle::core::Nil>> }
        } else {
            quote! {
                drizzle::core::GroupedBy<
                    drizzle::core::Nil,
                    drizzle::core::Cons<#zst_ident, drizzle::core::Nil>,
                >
            }
        };

        let column_code = quote! {
            impl<'a> ::core::default::Default for &'a #zst_ident {
                fn default() -> Self {
                    static COLUMN: #zst_ident = #zst_ident;
                    &COLUMN
                }
            }

            impl #zst_ident {
                pub const fn new() -> #zst_ident {
                    #zst_ident
                }

                #marker_const
            }

            impl<'a> SQLSchema<'a, &'a str, PostgresValue<'a>> for #zst_ident {
                const NAME: &'static str = #name;
                const TYPE: &'a str = #col_type;
                const SQL: &'static str = #sql;
            }

            impl SQLColumnInfo for #zst_ident {
                fn name(&self) -> &'static str {
                    <Self as SQLSchema<'_, &'static str, PostgresValue<'_>>>::NAME
                }
                fn r#type(&self) -> &'static str {
                    <Self as SQLSchema<'_, &'static str, PostgresValue<'_>>>::TYPE
                }
                fn is_primary_key(&self) -> bool {
                    <Self as SQLColumn<'_, PostgresValue<'_>>>::PRIMARY_KEY
                }
                fn is_not_null(&self) -> bool {
                    <Self as SQLColumn<'_, PostgresValue<'_>>>::NOT_NULL
                }
                fn is_unique(&self) -> bool {
                    <Self as SQLColumn<'_, PostgresValue<'_>>>::UNIQUE
                }
                fn has_default(&self) -> bool {
                    #has_default
                }
                fn table(&self) -> &'static dyn SQLTableInfo {
                    static TABLE: #struct_ident = #struct_ident::new();
                    &TABLE
                }
            }

            impl<'a> SQLColumn<'a, PostgresValue<'a>> for #zst_ident {
                type Table = #struct_ident;
                type TableType = PostgresSchemaType;
                type ForeignKeys = #foreign_keys_type;
                type Type = #decoded_value_type;

                const PRIMARY_KEY: bool = #is_primary;
                const NOT_NULL: bool = #is_not_null || #is_primary;
                const UNIQUE: bool = #is_unique;
                const DEFAULT: Option<Self::Type> = #default_const;

                fn default_fn(&'a self) -> Option<impl Fn() -> Self::Type> {
                    #default_fn_body
                }
            }

            impl PostgresColumn<'_> for #zst_ident {
                const SERIAL: bool = #is_serial_expr;
                const BIGSERIAL: bool = #is_bigserial_expr;
                const GENERATED_IDENTITY: bool = #is_generated_identity;
                const IDENTITY_ALWAYS: bool = #is_identity_always;
            }

            impl #column_of<#struct_ident> for #zst_ident {}
            #column_scope_impl
            impl #column_value_type for #zst_ident {
                type ValueType = #value_type;
            }
            impl #expr_value_type for #zst_ident {
                type ValueType = #decoded_value_type;
                type OrNull = #decoded_or_null;
            }
            impl #into_select_target for #zst_ident {
                type Marker = #select_cols<(#zst_ident,)>;
            }
            impl drizzle::core::expr::HasAggStatus for #zst_ident {
                type Status = drizzle::core::expr::AllScalar;
            }
            impl drizzle::core::GroupByIdentity for #zst_ident {
                type Identity = #zst_ident;
            }
            #column_not_null_impl
            #insert_column_impl

            impl<'a> ToSQL<'a, PostgresValue<'a>> for #zst_ident {
                fn to_sql(&self) -> SQL<'a, PostgresValue<'a>> {
                    SQL::column(drizzle::core::ColumnRef::sql(
                        <#struct_ident as drizzle::core::DrizzleTable>::NAME,
                        #name,
                    ))
                }
            }
            impl<'a> drizzle::core::IntoGroupBy<'a, PostgresValue<'a>> for #zst_ident {
                type Grouped = #grouped_ty;
            }

            // Expr trait implementation for type-safe expressions
            #expr_impl
            #custom_comparison_operand_impls

            // Arithmetic operators for numeric columns
            #arithmetic_ops

            // Include enum implementation if this is an enum field
            #enum_impl
        };
        all_column_code.extend(column_code);
    }
    Ok((all_column_code, column_zst_idents))
}

/// Generate column field definitions for the main struct
pub fn generate_column_fields(
    ctx: &MacroContext,
    column_zst_idents: &[TokenStream],
) -> TokenStream {
    let mut field_definitions = Vec::new();

    for (field_info, column_ident) in ctx.field_infos.iter().zip(column_zst_idents) {
        let field_name = &field_info.ident;
        let field_vis = &field_info.vis;

        let field_def = quote! {
            #field_vis #field_name: #column_ident,
        };

        field_definitions.push(field_def);
    }

    quote! {
        #(#field_definitions)*
    }
}

/// Generate column accessor methods and implementations
pub fn generate_column_accessors(
    ctx: &MacroContext,
    column_zst_idents: &[TokenStream],
) -> TokenStream {
    let struct_ident = ctx.struct_ident;
    let accessor_impls: Vec<TokenStream> = Vec::new();

    // Table accessor methods
    let _field_accessors: Vec<_> = ctx
        .field_infos
        .iter()
        .zip(column_zst_idents)
        .map(|(field_info, column_ident)| {
            let field_name = &field_info.ident;
            quote! {
                pub #field_name: #column_ident,
            }
        })
        .collect();

    // Fix the field_name references
    let field_names: Vec<_> = ctx
        .field_infos
        .iter()
        .map(|field_info| &field_info.ident)
        .collect();

    // Generate column constant accessors like SQLite version
    let const_defs =
        ctx.field_infos
            .iter()
            .zip(column_zst_idents.iter())
            .map(|(info, zst_ident)| {
                let const_name = &info.ident;
                quote! {
                    pub const #const_name: #zst_ident = #zst_ident;
                }
            });

    let table_impl = quote! {
        #[allow(non_upper_case_globals)]
        impl #struct_ident {
            pub const fn new() -> Self {
                Self {
                    #(#field_names: #column_zst_idents,)*
                }
            }
            #(#const_defs)*
        }
    };

    quote! {
        #(#accessor_impls)*
        #table_impl
    }
}
