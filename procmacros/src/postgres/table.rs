//! What PostgreSQL adds to the table macro.

mod ddl;
mod rows;

use drizzle_migrations::attributes::postgres::{
    Column as ColumnKeys, ColumnType, Identity, Table as Keys,
};
use drizzle_migrations::attributes::{ForeignKey, RustType};
use drizzle_types::postgres::PostgreSQLType;
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;

use crate::common::const_sql::ConstSQL;
use crate::common::table::{FieldInfo, Table, TableDialect, TraitConst, option};
#[cfg(feature = "query")]
use {
    crate::common::types::rust_type,
    drizzle_migrations::attributes::{option_inner, vec_inner},
};

pub const PUBLIC: &str = "public";

pub struct Postgres;

type Info = FieldInfo<Postgres>;

impl Info {
    fn has_json(&self) -> bool {
        matches!(
            self.sql.sql_type,
            Some(PostgreSQLType::Json | PostgreSQLType::Jsonb)
        )
    }

    fn is_serial(&self) -> bool {
        self.sql
            .sql_type
            .as_ref()
            .is_some_and(PostgreSQLType::is_serial)
    }

    fn identity(&self) -> Option<&Identity> {
        self.attrs.dialect.identity.as_ref()
    }

    /// The type in `CREATE TABLE`, which quotes the name of an enum.
    fn ddl_type(&self) -> TokenStream {
        if self.sql.sql_type.is_some() {
            return Postgres::sql_type(self);
        }
        let ty = &self.base_type;
        let codec = Postgres::column_codec();
        quote!(<#ty as #codec>::DDL_TYPE)
    }

    /// The value after `DEFAULT`.
    fn default_sql(&self) -> Option<ConstSQL> {
        if let Some(variant) = &self.sql.enum_default {
            let ty = &self.base_type;
            let mut sql = ConstSQL::default();
            sql.push_const(quote!(drizzle::core::enum_default_literal::<#ty>(#variant)));
            return Some(sql);
        }
        let default = self.attrs.default.as_ref()?;
        Some(default.sql.as_str().into())
    }
}

/// The type in `drizzle::postgres::types` that stands for `sql_type`.
fn marker(sql_type: &PostgreSQLType) -> TokenStream {
    let name = match sql_type {
        PostgreSQLType::Smallint | PostgreSQLType::Smallserial => "Int2",
        PostgreSQLType::Integer | PostgreSQLType::Serial => "Int4",
        PostgreSQLType::Bigint | PostgreSQLType::Bigserial => "Int8",
        PostgreSQLType::Real => "Float4",
        PostgreSQLType::DoublePrecision => "Float8",
        PostgreSQLType::Lseg => "LineSegment",
        PostgreSQLType::Box => "Rect",
        PostgreSQLType::Path => "LineString",
        PostgreSQLType::Bit | PostgreSQLType::Varbit => "BitString",
        PostgreSQLType::Enum(_) => "Enum",
        // The others have the name of their variant.
        other => &format!("{other:?}"),
    };
    let name = Ident::new(name, Span::call_site());
    quote!(drizzle::postgres::types::#name)
}

impl TableDialect for Postgres {
    const PREFIX: &'static str = "Postgres";
    const UNIQUE_SUFFIX: &'static str = "_key";
    const DEFAULT_SCHEMA: &'static str = PUBLIC;

    type ColumnKeys = ColumnKeys;

    fn module() -> TokenStream {
        quote!(drizzle::postgres)
    }

    fn value_type() -> TokenStream {
        quote!(drizzle::postgres::values::PostgresValue)
    }

    fn schema_type() -> TokenStream {
        quote!(drizzle::postgres::common::PostgresSchemaType)
    }

    fn column_codec() -> TokenStream {
        quote!(drizzle::postgres::traits::DrizzlePostgresColumn)
    }

    fn model_values() -> [TokenStream; 2] {
        [
            quote!(drizzle::postgres::values::PostgresInsertValue),
            quote!(drizzle::postgres::values::PostgresUpdateValue),
        ]
    }

    fn sql_type(field: &Info) -> TokenStream {
        if let Some(sql_type) = field.sql.sql_type() {
            return quote!(#sql_type);
        }
        let ty = &field.base_type;
        let codec = Self::column_codec();
        quote!(<#ty as #codec>::SQL_TYPE)
    }

    fn sql_type_marker(field: &Info) -> TokenStream {
        let Some(sql_type) = &field.sql.sql_type else {
            let ty = &field.base_type;
            let codec = Self::column_codec();
            return quote!(<#ty as #codec>::SQLType);
        };
        let marker = marker(sql_type);
        if field.sql.is_array {
            let nullable = if field.sql.has_null_elements {
                quote!(drizzle::core::types::Null)
            } else {
                quote!(drizzle::core::types::NonNull)
            };
            quote!(drizzle::core::types::Array<#marker, #nullable>)
        } else {
            marker
        }
    }

    fn codec(field: &Info) -> Option<TokenStream> {
        let ty = &field.base_type;
        field.sql.sql_type.is_none().then(|| quote!(#ty))
    }

    fn has_default(field: &Info) -> bool {
        field.attrs.default.is_some() || field.is_serial()
    }

    fn is_json(field: &Info) -> bool {
        field.has_json()
    }

    fn is_json_payload(field: &Info) -> bool {
        field.has_json() && field.sql.rust_type != RustType::Json
    }

    fn is_numeric(field: &Info) -> bool {
        !field.sql.is_array
            && matches!(
                field.sql.sql_type,
                Some(
                    PostgreSQLType::Smallint
                        | PostgreSQLType::Integer
                        | PostgreSQLType::Bigint
                        | PostgreSQLType::Smallserial
                        | PostgreSQLType::Serial
                        | PostgreSQLType::Bigserial
                        | PostgreSQLType::Real
                        | PostgreSQLType::DoublePrecision
                        | PostgreSQLType::Numeric
                )
            )
    }

    fn numbers_rows(_table: &Table<Self>, field: &Info) -> bool {
        field.is_serial() || field.identity().is_some()
    }

    fn is_writable(field: &Info) -> bool {
        let is_always_identity = field
            .identity()
            .is_some_and(|identity| !identity.by_default);
        field.attrs.generated.is_none() && !is_always_identity
    }

    fn column_definition(_table: &Table<Self>, field: &Info) -> ConstSQL {
        ddl::column(field)
    }

    fn create_table(table: &Table<Self>) -> ConstSQL {
        ddl::create_table(table)
    }

    fn foreign_key_name(table: &Table<Self>, key: &ForeignKey) -> ConstSQL {
        ddl::foreign_key_name(table, key).into()
    }

    fn primary_key_name(table: &Table<Self>) -> Option<String> {
        let name = table.attrs.primary_key_name.clone();
        Some(name.unwrap_or_else(|| format!("{}_pkey", table.name)))
    }

    fn schema(table: &Table<Self>) -> Option<String> {
        let schema = table.attrs.dialect.schema.as_deref();
        Some(schema.unwrap_or(PUBLIC).to_owned())
    }

    fn column_metadata(table: &Table<Self>, field: &Info) -> TokenStream {
        let sql_type = Self::sql_type(field);
        let dimensions = option(field.sql.is_array.then_some(quote!(1)));
        let is_serial = field.is_serial();
        let is_bigserial = field.sql.sql_type == Some(PostgreSQLType::Bigserial);
        let identity = option(
            field
                .identity()
                .map(|identity| ddl::identity(table, &field.column_name, identity)),
        );
        let codec = Self::codec(field).map(|ty| {
            let codec = Self::column_codec();
            quote!(<#ty as #codec>)
        });
        let type_schema = codec.map_or_else(
            || quote!(::core::option::Option::None),
            |codec| {
                quote! {
                    if #codec::NEEDS_CREATE_TYPE {
                        ::core::option::Option::Some(#codec::SCHEMA)
                    } else {
                        ::core::option::Option::None
                    }
                }
            },
        );
        let default = option(field.default_sql());
        let generated = field.attrs.generated.as_ref();
        let expression = option(generated.map(|generated| &generated.expression));
        let stored = generated.is_some_and(|generated| generated.stored);
        let collate = option(field.attrs.collate.as_ref());
        let comment = option(field.comment.as_ref());
        let is_enum = field.attrs.dialect.sql_type == Some(ColumnType::Enum);
        let variants = option(is_enum.then(|| {
            let ty = &field.base_type;
            quote!(<#ty as drizzle::core::SQLEnumVariants>::VARIANTS)
        }));
        quote! {
            PostgreSQL {
                postgres_type: #sql_type,
                dimensions: #dimensions,
                is_serial: #is_serial,
                is_bigserial: #is_bigserial,
                identity: #identity,
                type_schema: #type_schema,
                default: #default,
                generated_expression: #expression,
                generated_stored: #stored,
                collate: #collate,
                comment: #comment,
                enum_variants: #variants,
            }
        }
    }

    fn table_metadata(table: &Table<Self>) -> TokenStream {
        let Keys {
            schema: _,
            unlogged,
            temporary,
            inherits,
            tablespace,
            rls,
        } = &table.attrs.dialect;
        let inherits = option(inherits.as_ref());
        let tablespace = option(tablespace.as_ref());
        let comment = option(table.comment.as_ref());
        quote! {
            PostgreSQL {
                is_unlogged: #unlogged,
                is_temporary: #temporary,
                inherits: #inherits,
                tablespace: #tablespace,
                is_rls_enabled: #rls,
                comment: #comment,
            }
        }
    }

    fn column_consts(_table: &Table<Self>, field: &Info) -> Vec<TraitConst> {
        let identity = field.identity();
        let sql_type = field.sql.sql_type.as_ref();
        vec![
            TraitConst::flag("SERIAL", sql_type == Some(&PostgreSQLType::Serial)),
            TraitConst::flag("BIGSERIAL", sql_type == Some(&PostgreSQLType::Bigserial)),
            TraitConst::flag("GENERATED_IDENTITY", identity.is_some()),
            TraitConst::flag(
                "IDENTITY_ALWAYS",
                identity.is_none_or(|identity| !identity.by_default),
            ),
        ]
    }

    fn table_impls(table: &Table<Self>) -> TokenStream {
        let ident = &table.ident;
        let targets = table.dependencies();
        quote! {
            #(const _: () = drizzle::core::check_foreign_key_tables(
                &<#ident as drizzle::core::DrizzleTable>::TABLE_REF,
                &<#targets as drizzle::core::DrizzleTable>::TABLE_REF,
            );)*
        }
    }

    fn row_impls(table: &Table<Self>) -> TokenStream {
        rows::row_impls(table)
    }

    #[cfg(feature = "query")]
    fn json_decoder(field: &Info) -> Option<TokenStream> {
        let ty = &field.base_type;
        if field.attrs.dialect.sql_type == Some(ColumnType::Enum) {
            return Some(quote!(|raw| drizzle::core::query::decode_enum::<#ty>(&raw)));
        }
        if field.has_json() {
            return None;
        }
        let text = quote! {
            |raw| <#ty as drizzle::postgres::values::FromProjectedText>::from_projected_text(&raw)
        };
        if field.sql.is_array {
            return is_read_from_text(value_type(field)).then_some(text);
        }
        if Self::codec(field).is_some() {
            let codec = Self::column_codec();
            return Some(quote!(|raw| <#ty as #codec>::decode_json(&raw)));
        }
        let bytes = quote!(drizzle::core::query::decode_postgres_bytea);
        Some(match field.sql.rust_type {
            // `bytea` is hexadecimal text in JSON.
            RustType::Blob => bytes,
            // `Bytes` borrows only from `'static` slices.
            RustType::Bytes => quote! {
                |raw| #bytes(raw).map(|bytes| bytes.into_iter().collect::<#ty>())
            },
            RustType::SmallVec | RustType::ArrayVec | RustType::ByteArray => quote! {
                |raw| {
                    <#ty as ::core::convert::TryFrom<&[u8]>>::try_from(#bytes(raw)?.as_slice())
                        .map_err(|error| {
                            drizzle::error::DrizzleError::ConversionError(
                                drizzle::core::alloc::string::ToString::to_string(&error).into(),
                            )
                        })
                }
            },
            rust_type if is_read_from_text(rust_type) => text,
            _ => return None,
        })
    }

    #[cfg(feature = "query")]
    fn json_projection(field: &Info) -> Option<TokenStream> {
        if let Some(codec) = Self::codec(field) {
            return Some(quote! {
                drizzle::postgres::traits::json_projection(
                    <#codec as drizzle::postgres::traits::DrizzlePostgresColumn>::SQL_TYPE,
                )
            });
        }
        // As a JSON number, a `numeric` would be read as an `f64`, and `NaN` and
        // the infinities have none.
        let is_text = !field.has_json()
            && field.attrs.dialect.sql_type != Some(ColumnType::Enum)
            && matches!(
                value_type(field),
                RustType::F32 | RustType::F64 | RustType::Decimal
            );
        let kind = if field.sql.is_array {
            quote!(TextArray)
        } else {
            quote!(Text)
        };
        is_text.then(|| quote!(drizzle::core::query::JsonProjectionKind::#kind))
    }
}

/// The type of the field, or of the elements of an array.
#[cfg(feature = "query")]
fn value_type(field: &Info) -> RustType {
    match vec_inner(&field.base_type).filter(|_| field.sql.is_array) {
        Some(element) => rust_type(option_inner(element).unwrap_or(element)),
        None => field.sql.rust_type,
    }
}

/// Whether serde's impl for the type may not read the text that PostgreSQL
/// prints for it, so that relational queries have to decode it themselves.
#[cfg(feature = "query")]
const fn is_read_from_text(ty: RustType) -> bool {
    matches!(
        ty,
        RustType::F32
            | RustType::F64
            | RustType::Decimal
            | RustType::Uuid
            | RustType::Date
            | RustType::Time
            | RustType::DateTime
            | RustType::Timestamp
            | RustType::Duration
            | RustType::IpAddr
            | RustType::IpCidr
            | RustType::Point
            | RustType::Rect
            | RustType::LineString
            | RustType::BitVec
    )
}
