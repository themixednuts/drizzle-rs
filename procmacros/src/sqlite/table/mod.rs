pub mod alias;
pub mod attributes;
pub mod column_definitions;
pub mod context;
mod ddl;
#[cfg(any(feature = "rusqlite", feature = "libsql", feature = "turso"))]
mod drivers;
mod errors;
mod json;
pub mod models;
pub mod traits;
mod validation;

#[cfg(feature = "rusqlite")]
pub mod rusqlite;

#[cfg(feature = "turso")]
pub mod turso;

#[cfg(feature = "libsql")]
pub mod libsql;

use super::field::{FieldInfo, generate_table_meta_json};
use crate::common::{
    count_primary_keys, required_fields_pattern, struct_fields, table_name_from_attrs,
};
use alias::generate_aliased_table;
pub use attributes::TableAttributes;
use column_definitions::{
    generate_column_accessors, generate_column_definitions, generate_column_fields,
};
use context::MacroContext;
use ddl::generate_const_ddl;
use models::generate_model_definitions;
use traits::generate_table_impls;
use validation::{
    generate_codec_storage_validations, generate_default_validations, validate_strict_affinity,
};

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use syn::{DeriveInput, Result};

// ============================================================================
// Main Macro Entry Point
// ============================================================================

pub fn table_attr_macro(input: &DeriveInput, attrs: &TableAttributes) -> Result<TokenStream> {
    // -------------------
    // 1. Setup Phase
    // -------------------
    let struct_ident = &input.ident;
    let struct_vis = &input.vis;
    let table_name = table_name_from_attrs(struct_ident, attrs.name.clone());

    let fields = struct_fields(input, "SQLiteTable")?;
    let struct_attrs = crate::common::forwarded_struct_attrs(input, "SQLiteTable")?;

    let primary_key_count = count_primary_keys(fields, |field| {
        Ok(FieldInfo::from_field(field, false)?.is_primary())
    })?;
    let is_composite_pk = primary_key_count > 1;
    if primary_key_count == 0
        && let Some(name) = &attrs.primary_key_name
    {
        return Err(syn::Error::new_spanned(
            struct_ident,
            format!(
                "PRIMARY_KEY(name = \"{name}\") names the primary key, but no field is marked #[column(primary)]"
            ),
        ));
    }

    let field_infos = fields
        .iter()
        .map(|field| FieldInfo::from_field(field, is_composite_pk))
        .collect::<Result<Vec<_>>>()?;

    validate_strict_affinity(&field_infos, attrs.strict)?;
    validation::validate_autoincrement(&field_infos, attrs.without_rowid)?;
    if attrs.primary_key_name.is_some()
        && let Some(field) = field_infos.iter().find(|field| field.is_autoincrement)
    {
        return Err(syn::Error::new_spanned(
            field.ident,
            format!(
                "column `{}` uses AUTOINCREMENT, which needs an unnamed inline PRIMARY KEY; PRIMARY_KEY(name = \"...\") writes a table constraint",
                field.column_name
            ),
        ));
    }
    crate::common::constraints::validate_keys(&field_infos, &attrs.composite_foreign_keys)?;

    // Calculate required fields pattern for const generic
    let required_fields_pattern = required_fields_pattern(&field_infos, |info| {
        info.is_nullable
            || info.has_default
            || info.default_fn.is_some()
            || info.generated_column.is_some()
            || info.is_rowid_alias(attrs.without_rowid)
    });

    // Generate table metadata JSON for drizzle-kit compatible migrations
    let table_meta_json = generate_table_meta_json(&table_name, &field_infos, attrs);

    // Generate table marker const for IDE hover documentation
    let table_marker_const = generate_table_marker_const(struct_ident, &attrs.marker_exprs);

    let ctx = MacroContext {
        struct_ident,
        struct_vis: &input.vis,
        table_name,
        field_infos: &field_infos,
        select_model_ident: format_ident!("Select{}", struct_ident),
        select_model_partial_ident: format_ident!("PartialSelect{}", struct_ident),
        insert_model_ident: format_ident!("Insert{}", struct_ident),
        update_model_ident: format_ident!("Update{}", struct_ident),
        attrs,
        is_composite_pk,
    };

    // JSON fields convert through `drizzle::core::Json<T>`; nothing is
    // generated for them beyond the model conversions.
    json::validate_json_fields(&ctx)?;

    // -------------------
    // 2. Generation Phase
    // -------------------

    let field_idents: Vec<&Ident> = field_infos.iter().map(|info| info.ident).collect();
    let columns_module = crate::common::column_types::generate_columns_module(
        struct_ident,
        struct_vis,
        &field_idents,
        &ctx.table_name,
    );
    let (column_definitions, column_zst_idents) = generate_column_definitions(&ctx)?;
    let column_fields = generate_column_fields(&ctx, &column_zst_idents);
    let column_accessors = generate_column_accessors(&ctx, &column_zst_idents);
    let table_impls = generate_table_impls(&ctx, &column_zst_idents, &required_fields_pattern)?;
    let model_definitions =
        generate_model_definitions(&ctx, &column_zst_idents, &required_fields_pattern);
    let alias_definitions = generate_aliased_table(&ctx)?;

    #[cfg(feature = "rusqlite")]
    let rusqlite_impls = rusqlite::generate_rusqlite_impls(&ctx)?;

    #[cfg(not(feature = "rusqlite"))]
    let rusqlite_impls = quote!();

    #[cfg(feature = "turso")]
    let turso_impls = turso::generate_turso_impls(&ctx)?;

    #[cfg(not(feature = "turso"))]
    let turso_impls = quote!();

    #[cfg(feature = "libsql")]
    let libsql_impls = libsql::generate_libsql_impls(&ctx)?;

    #[cfg(not(feature = "libsql"))]
    let libsql_impls = quote!();

    // Generate query API code (relation ZSTs, accessors, JSON decoders)
    #[cfg(feature = "query")]
    let query_api_impls = generate_query_api_impls(&ctx);
    #[cfg(not(feature = "query"))]
    let query_api_impls = quote!();

    // Generate compile-time validation for default literals
    let default_validations = generate_default_validations(&field_infos);
    let codec_storage_validations = generate_codec_storage_validations(&field_infos);

    // Generate const DDL definitions
    let const_ddl = generate_const_ddl(&ctx);

    let table_name = &ctx.table_name;
    let expanded = quote! {
        // Compile-time validation for default literals
        #default_validations
        #codec_storage_validations

        // Table marker const for IDE hover documentation
        #table_marker_const

        #struct_attrs
        #[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
         #struct_vis struct #struct_ident {
         #column_fields
        }

        impl<'a> ::core::default::Default for &'a #struct_ident {
            fn default() -> Self {
                static TABLE: #struct_ident = #struct_ident::new();
                &TABLE
            }
        }

        impl #struct_ident {
            /// The table name as used in SQL statements.
            /// This respects the `name = "..."` attribute if specified,
            /// otherwise uses the snake_case version of the struct name.
            pub const TABLE_NAME: &'static str = #table_name;

            /// Table metadata in drizzle-kit compatible JSON format.
            ///
            /// This constant contains the schema metadata for migrations,
            /// matching the format used by drizzle-kit snapshots.
            pub const __DRIZZLE_TABLE_META: &'static str = #table_meta_json;

            #const_ddl
        }

        #columns_module
        #column_accessors
        #column_definitions
        #table_impls
        #model_definitions
        #alias_definitions
        #rusqlite_impls
        #turso_impls
        #libsql_impls
        #query_api_impls
    };

    Ok(expanded)
}

/// Generate query API impls (`RelationDef`, accessors, JSON decoders) for `SQLite`.
///
/// Shared by both `#[SQLiteTable]` and `#[SQLiteView]`.
#[cfg(feature = "query")]
pub fn generate_query_api_impls(ctx: &MacroContext) -> TokenStream {
    use crate::common::query::{FieldJsonInfo, TableKeys, generate_query_api};
    use crate::sqlite::field::{SQLiteType, TypeCategory};

    let struct_ident = ctx.struct_ident;
    let select_model_ident = &ctx.select_model_ident;
    let table_name = &ctx.table_name;

    let keys = TableKeys::new(
        ctx.field_infos,
        &ctx.attrs.composite_foreign_keys,
        ctx.attrs
            .unique_constraints
            .iter()
            .map(|unique| unique.columns.as_slice()),
        &crate::common::constraints::DialectTypes::sqlite(),
    );

    let partial_select_model_ident = &ctx.select_model_partial_ident;

    // Collect field info for JSON decoder generation
    let field_json_infos: Vec<FieldJsonInfo> = ctx
        .field_infos
        .iter()
        .map(|f| {
            // Determine mutually-exclusive read strategy. JSON documents are
            // TEXT, embedded as JSON strings, so they win over the payload's
            // own shape. UUID wins over blob (UUIDs are stored as BLOB
            // internally but parsed from strings in JSON). Bool is checked
            // against the base Rust type.
            let storage = if f.is_json_column() {
                crate::common::query::FieldStorageKind::SQLiteJson
            } else if f.is_uuid {
                crate::common::query::FieldStorageKind::SQLiteUuid
            } else if crate::common::type_is_bool(f.base_type) {
                crate::common::query::FieldStorageKind::Bool
            } else if f.uses_sqlite_column_codec() {
                crate::common::query::FieldStorageKind::SQLiteColumn
            } else if matches!(f.type_category(), TypeCategory::DateTime) {
                crate::common::query::FieldStorageKind::SQLiteTemporal
            } else if matches!(f.column_type, SQLiteType::Blob) {
                crate::common::query::FieldStorageKind::Blob
            } else {
                crate::common::query::FieldStorageKind::Plain
            };
            FieldJsonInfo {
                ident: f.ident.clone(),
                column_name: f.column_name.clone(),
                is_nullable: f.is_nullable,
                is_json: f.is_json,
                storage,
                projection: crate::common::query::FieldProjectionKind::Native,
                enum_storage: None,
                base_type: f.base_type.clone(),
                select_type: crate::sqlite::table::context::MacroContext::get_field_type_for_model(
                    f,
                    crate::common::ModelType::Select,
                ),
                partial_select_type:
                    crate::sqlite::table::context::MacroContext::get_field_type_for_model(
                        f,
                        crate::common::ModelType::PartialSelect,
                    ),
            }
        })
        .collect();

    generate_query_api(
        struct_ident,
        ctx.struct_vis,
        None,
        table_name,
        select_model_ident,
        partial_select_model_ident,
        &keys,
        &field_json_infos,
    )
}

/// Generate a const that references the original table marker tokens from the attribute.
///
/// This creates hidden const bindings that use the exact tokens from `#[SQLiteTable(STRICT)]`,
/// enabling rust-analyzer to resolve them and provide hover documentation.
fn generate_table_marker_const(
    struct_ident: &Ident,
    marker_exprs: &[syn::ExprPath],
) -> TokenStream {
    if marker_exprs.is_empty() {
        return TokenStream::new();
    }

    let marker_const_name = format_ident!(
        "_TABLE_ATTR_MARKERS_{}",
        struct_ident.to_string().to_ascii_uppercase()
    );

    // Generate individual let bindings for each marker since they may be different types
    // (TableMarker for STRICT/WITHOUT_ROWID, NameMarker for NAME)
    quote! {
        /// Hidden const that references the original table attribute markers.
        /// This enables IDE hover documentation for `#[SQLiteTable(...)]` attributes.
        #[doc(hidden)]
        #[allow(dead_code)]
        const #marker_const_name: () = {
            #( let _ = #marker_exprs; )*
        };
    }
}
