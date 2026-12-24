use super::context::MacroContext;
use crate::common::models::{self, ModelField, Models};
use crate::common::rust_type_to_nullability;
use crate::paths::core as core_paths;
use crate::paths::mysql as mysql_paths;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

/// Generates the `Select`, `PartialSelect`, `Insert` and `Update` models.
pub fn generate_model_definitions(ctx: &MacroContext) -> TokenStream {
    let value = mysql_paths::mysql_value();
    let insert_value = mysql_paths::mysql_insert_value();
    let update_value = mysql_paths::mysql_update_value();
    let fields = ctx
        .field_infos
        .iter()
        .map(|field| {
            let base_type = &field.base_type;
            let sql_type = field.sql_type_marker();
            let nullable = rust_type_to_nullability(&field.field_type);
            ModelField {
                ident: &field.ident,
                column_name: &field.column_name,
                base_type,
                select_type: field.field_type.to_token_stream(),
                insert_type: quote!(#insert_value<'a, #value<'a>, #base_type>),
                update_type: quote! {
                    #update_value<'a, #value<'a>, #base_type, #sql_type, #nullable>
                },
                from_json: field
                    .is_json_payload()
                    .then(|| quote!(drizzle::core::json::JsonColumnValue::from_json)),
                nullable: field.is_nullable,
                default_fn: field.default_fn.as_ref().map(ToTokens::to_token_stream),
                required: !MacroContext::is_field_optional_in_insert(field),
                writable: field.generated_column.is_none(),
            }
        })
        .collect();
    let models = models::generate(&Models {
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
    });
    let row_impls = select_row_impls(ctx);
    quote! {
        #models
        #row_impls
    }
}

/// Reads the select model from the columns of a row, in table order.
fn select_row_impls(ctx: &MacroContext) -> TokenStream {
    let select_ident = &ctx.select_model_ident;
    let field_count = ctx.field_infos.len();
    let row_field_inits = ctx
        .field_infos
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let field_name = &field.ident;
            let field_type = &field.field_type;
            if field.is_custom_type {
                let codec_type = field.codec_type();
                let decode = if field.is_json_payload() {
                    quote!(row.decode_column::<#codec_type>(offset + #index)?.into_inner())
                } else {
                    quote!(row.decode_column::<#codec_type>(offset + #index)?)
                };
                let decode = if field.is_nullable {
                    quote! {
                        if row.is_null_at(offset + #index)? {
                            ::std::option::Option::None
                        } else {
                            ::std::option::Option::Some(#decode)
                        }
                    }
                } else {
                    decode
                };
                return quote!(#field_name: #decode,);
            }
            quote! {
                #field_name: <#field_type as drizzle::core::FromDrizzleRow<
                    drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
                >>::from_row_at(row, offset + #index)?,
            }
        })
        .collect::<Vec<_>>();
    let type_set_cons = core_paths::type_set_cons();
    let type_set_nil = core_paths::type_set_nil();
    let column_list = ctx
        .field_infos
        .iter()
        .rev()
        .fold(quote!(#type_set_nil), |tail, field| {
            let ty = &field.field_type;
            quote!(#type_set_cons<#ty, #tail>)
        });

    quote! {
        impl<'__drizzle_row, __DrizzleRow: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
            drizzle::core::FromDrizzleRow<
                drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
            > for #select_ident
        {
            const COLUMN_COUNT: usize = #field_count;

            fn from_row_at(
                row: &drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>,
                offset: usize,
            ) -> ::std::result::Result<Self, drizzle::error::DrizzleError> {
                ::std::result::Result::Ok(Self {
                    #(#row_field_inits)*
                })
            }
        }

        impl<'__drizzle_row, __DrizzleRow: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
            drizzle::core::NullProbeRow<
                drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
            > for #select_ident
        {
            fn is_null_at(
                row: &drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>,
                offset: usize,
            ) -> ::std::result::Result<bool, drizzle::error::DrizzleError> {
                for column in offset..offset + #field_count {
                    if !row.is_null_at(column)? {
                        return ::std::result::Result::Ok(false);
                    }
                }
                ::std::result::Result::Ok(true)
            }
        }

        impl<'__drizzle_row, __DrizzleRow: drizzle::mysql::driver::MySQLRowAccess + ?Sized>
            drizzle::core::RowColumnList<
                drizzle::mysql::driver::MySQLRow<'__drizzle_row, __DrizzleRow>
            > for #select_ident
        {
            type Columns = #column_list;
        }
    }
}
