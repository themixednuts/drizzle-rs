//! What SQLite adds to the table macro.

mod ddl;
mod rows;

use drizzle_migrations::attributes::sqlite::{Column as ColumnKeys, Table as Keys};
use drizzle_migrations::attributes::{ForeignKey, GeneratedColumn, RustType};
use drizzle_types::Dialect;
use drizzle_types::parens::parenthesize;
use drizzle_types::sqlite::SQLiteType;
use proc_macro2::TokenStream;
use quote::quote;

use crate::common::const_sql::ConstSql;
use crate::common::table::{FieldInfo, Table, TableDialect, TraitConst, option};

pub struct SQLite;

type Info = FieldInfo<SQLite>;

impl Info {
    fn stores(&self, sql_type: SQLiteType) -> bool {
        self.sql.sql_type == Some(sql_type)
    }

    /// The value after `DEFAULT`.
    fn default_sql(&self) -> Option<ConstSql> {
        if let Some(variant) = &self.sql.enum_default {
            let ty = &self.base_type;
            let mut sql = ConstSql::default();
            sql.push_const(quote!(drizzle::core::enum_default_literal::<#ty>(#variant)));
            return Some(sql);
        }
        let default = self.attrs.default.as_ref()?;
        Some(default.sql.as_str().into())
    }

    /// Whether the column is the table's rowid, which SQLite fills when an
    /// insert leaves it out.
    fn is_rowid(&self, table: &Table<SQLite>) -> bool {
        self.is_sole_primary_key
            && !table.attrs.dialect.without_rowid
            && !self.attrs.dialect.is_enum
            && self.stores(SQLiteType::Integer)
    }
}

/// The expression of a generated column with the parentheses its syntax needs.
fn generated_expression(generated: &GeneratedColumn) -> String {
    parenthesize(Dialect::SQLite, &generated.expression).into_owned()
}

/// The type in `drizzle::sqlite::types` that stands for `sql_type`.
fn marker(sql_type: SQLiteType) -> TokenStream {
    match sql_type {
        SQLiteType::Integer => quote!(drizzle::sqlite::types::Integer),
        SQLiteType::Text => quote!(drizzle::sqlite::types::Text),
        SQLiteType::Real => quote!(drizzle::sqlite::types::Real),
        SQLiteType::Blob => quote!(drizzle::sqlite::types::Blob),
        SQLiteType::Numeric => quote!(drizzle::sqlite::types::Numeric),
        SQLiteType::Any => quote!(drizzle::sqlite::types::Any),
    }
}

impl TableDialect for SQLite {
    const PREFIX: &'static str = "SQLite";
    const UNIQUE_SUFFIX: &'static str = "_unique";

    type ColumnKeys = ColumnKeys;

    fn module() -> TokenStream {
        quote!(drizzle::sqlite)
    }

    fn value_type() -> TokenStream {
        quote!(drizzle::sqlite::values::SQLiteValue)
    }

    fn schema_type() -> TokenStream {
        quote!(drizzle::sqlite::common::SQLiteSchemaType)
    }

    fn column_codec() -> TokenStream {
        quote!(drizzle::sqlite::traits::DrizzleSQLiteColumn)
    }

    fn model_values() -> [TokenStream; 2] {
        [
            quote!(drizzle::sqlite::values::SQLiteInsertValue),
            quote!(drizzle::sqlite::values::SQLiteUpdateValue),
        ]
    }

    fn sql_type(field: &Info) -> TokenStream {
        match field.sql.sql_type {
            Some(sql_type) if !field.sql.has_codec => {
                let name = sql_type.to_sql_type();
                quote!(#name)
            }
            _ => {
                let marker = Self::sql_type_marker(field);
                quote!(<#marker as drizzle::sqlite::traits::SQLiteAffinity>::SQL_TYPE)
            }
        }
    }

    fn sql_type_marker(field: &Info) -> TokenStream {
        match field.sql.sql_type {
            Some(sql_type) if !field.sql.has_codec => marker(sql_type),
            _ => {
                let ty = &field.base_type;
                let codec = Self::column_codec();
                quote!(<#ty as #codec>::SQLType)
            }
        }
    }

    fn codec(field: &Info) -> Option<TokenStream> {
        let ty = &field.base_type;
        field.sql.has_codec.then(|| quote!(#ty))
    }

    fn is_json(field: &Info) -> bool {
        field.sql.is_json
    }

    fn is_json_payload(field: &Info) -> bool {
        field.sql.is_json && field.sql.rust_type != RustType::Json
    }

    fn is_numeric(field: &Info) -> bool {
        matches!(
            field.sql.sql_type,
            Some(SQLiteType::Integer | SQLiteType::Real | SQLiteType::Numeric)
        )
    }

    fn numbers_rows(table: &Table<Self>, field: &Info) -> bool {
        field.is_rowid(table)
    }

    fn model_value_types(field: &Info) -> [TokenStream; 2] {
        let ty = &field.base_type;
        let ty = quote!(#ty);
        let text = quote!(drizzle::core::alloc::string::String);
        match field.sql.rust_type {
            _ if field.sql.is_json || field.sql.has_codec => [ty.clone(), ty],
            // A `Uuid` binds as its bytes.
            RustType::Uuid if field.stores(SQLiteType::Text) => [text.clone(), text],
            RustType::String => [text, ty],
            RustType::Blob => [quote!(drizzle::core::alloc::vec::Vec<u8>), ty],
            _ => [ty.clone(), ty],
        }
    }

    fn json_setter(field: &Info) -> Option<TokenStream> {
        field
            .sql
            .is_json
            .then(|| quote!(drizzle::core::json::JsonColumnValue::from_json))
    }

    fn column_definition(table: &Table<Self>, field: &Info) -> ConstSql {
        ddl::column(table, field)
    }

    fn create_table(table: &Table<Self>) -> ConstSql {
        ddl::create_table(table)
    }

    fn foreign_key_name(table: &Table<Self>, key: &ForeignKey) -> ConstSql {
        ddl::foreign_key_name(table, key)
    }

    fn column_metadata(_table: &Table<Self>, field: &Info) -> TokenStream {
        let autoincrement = field.attrs.dialect.autoincrement;
        let default = option(field.default_sql());
        let generated = field.attrs.generated.as_ref();
        let expression = option(generated.map(generated_expression));
        let stored = generated.is_some_and(|generated| generated.stored);
        let collate = option(field.attrs.collate.as_ref());
        let variants = option(field.attrs.dialect.is_enum.then(|| {
            let ty = &field.base_type;
            quote!(<#ty as drizzle::core::SQLEnumVariants>::VARIANTS)
        }));
        quote! {
            SQLite {
                autoincrement: #autoincrement,
                default: #default,
                generated_expression: #expression,
                generated_stored: #stored,
                collate: #collate,
                enum_variants: #variants,
            }
        }
    }

    fn table_metadata(table: &Table<Self>) -> TokenStream {
        let Keys {
            strict,
            without_rowid,
        } = table.attrs.dialect;
        quote!(SQLite { without_rowid: #without_rowid, strict: #strict })
    }

    fn column_consts(_table: &Table<Self>, field: &Info) -> Vec<TraitConst> {
        vec![TraitConst::flag(
            "AUTOINCREMENT",
            field.attrs.dialect.autoincrement,
        )]
    }

    fn table_consts(table: &Table<Self>) -> Vec<TraitConst> {
        let keys = &table.attrs.dialect;
        vec![
            TraitConst::flag("WITHOUT_ROWID", keys.without_rowid),
            TraitConst::flag("STRICT", keys.strict),
        ]
    }

    fn table_impls(table: &Table<Self>) -> TokenStream {
        table.fields.iter().map(type_checks).collect()
    }

    fn row_impls(table: &Table<Self>) -> TokenStream {
        rows::row_impls(table)
    }

    #[cfg(feature = "query")]
    fn json_decoder(field: &Info) -> Option<TokenStream> {
        let ty = &field.base_type;
        Some(match field.sql.rust_type {
            // The document is stored as text, which JSON embeds as a string.
            _ if field.sql.is_json => quote!(drizzle::core::query::decode_json_text::<#ty>),
            _ if field.sql.has_codec => {
                let codec = Self::column_codec();
                quote!(|raw| <#ty as #codec>::decode_json(&raw))
            }
            RustType::Bool => quote!(drizzle::core::query::decode_bool),
            _ if is_real(field) => quote!(drizzle::core::query::decode_float::<#ty>),
            RustType::Date | RustType::Time | RustType::DateTime | RustType::Timestamp => {
                quote!(|raw| drizzle::sqlite::traits::decode_projected_temporal::<#ty>(&raw))
            }
            _ if Self::has_storage_tag(field) => {
                quote!(|raw| drizzle::sqlite::traits::decode_projected::<#ty>(&raw))
            }
            _ => return None,
        })
    }

    #[cfg(feature = "query")]
    fn json_projection(field: &Info) -> Option<TokenStream> {
        is_real(field).then(|| quote!(drizzle::core::query::JsonProjectionKind::Real))
    }

    #[cfg(feature = "query")]
    fn has_storage_tag(field: &Info) -> bool {
        !field.sql.is_json
            && (field.sql.has_codec
                || field.sql.rust_type == RustType::Uuid
                || field.stores(SQLiteType::Blob))
    }
}

/// Whether the column holds a float that no codec encodes.
#[cfg(feature = "query")]
fn is_real(field: &Info) -> bool {
    !field.sql.is_json
        && !field.sql.has_codec
        && matches!(field.sql.rust_type, RustType::F32 | RustType::F64)
}

/// Checks what only the compiler knows: that an explicit storage type is the
/// one the field's type uses.
fn type_checks(field: &Info) -> TokenStream {
    let Some(sql_type) = field.attrs.dialect.sql_type.filter(|_| field.sql.has_codec) else {
        return TokenStream::new();
    };
    let ty = &field.base_type;
    let marker = marker(sql_type);
    let codec = SQLite::column_codec();
    quote! {
        const _: fn() = || {
            fn stores<T: #codec<SQLType = #marker>>() {}
            stores::<#ty>();
        };
    }
}
