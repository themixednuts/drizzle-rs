use super::context::MacroContext;
use crate::common::models::{self, ModelField, Models};
use crate::common::rust_type_to_nullability;
use crate::paths::sqlite as sqlite_paths;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

/// Generates the `Select`, `PartialSelect`, `Insert` and `Update` models.
pub fn generate_model_definitions(ctx: &MacroContext) -> TokenStream {
    let value = sqlite_paths::sqlite_value();
    let insert_value = sqlite_paths::sqlite_insert_value();
    let update_value = sqlite_paths::sqlite_update_value();
    let fields = ctx
        .field_infos
        .iter()
        .map(|field| {
            let insert_type = field.insert_value_inner_type();
            let update_type = field.update_value_inner_type();
            let sql_type = field.sql_type_marker();
            let nullable = rust_type_to_nullability(field.field_type);
            ModelField {
                ident: field.ident,
                column_name: &field.column_name,
                base_type: field.base_type,
                select_type: field.get_select_type(),
                insert_type: quote!(#insert_value<'a, #value<'a>, #insert_type>),
                update_type: quote! {
                    #update_value<'a, #value<'a>, #update_type, #sql_type, #nullable>
                },
                from_json: field
                    .is_json_column()
                    .then(|| quote!(drizzle::core::json::JsonColumnValue::from_json)),
                nullable: field.is_nullable,
                default_fn: field.default_fn.as_ref().map(ToTokens::to_token_stream),
                required: !ctx.is_field_optional_in_insert(field),
                writable: field.generated_column.is_none(),
            }
        })
        .collect();
    models::generate(&Models {
        struct_ident: ctx.struct_ident,
        vis: ctx.struct_vis,
        select: &ctx.select_model_ident,
        partial_select: &ctx.select_model_partial_ident,
        insert: &ctx.insert_model_ident,
        update: &ctx.update_model_ident,
        value,
        insert_value,
        update_value,
        fields,
    })
}
