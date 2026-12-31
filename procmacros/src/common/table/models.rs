//! Describes a table's columns to [`crate::common::models`].

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

use super::{Table, TableDialect};
use crate::common::models::{ModelField, Models, generate};

/// Generates the `Select`, `PartialSelect`, `Insert` and `Update` models.
pub fn models<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let value = D::value_type();
    let [insert_value, update_value] = D::model_values();
    let fields = table
        .fields
        .iter()
        .map(|field| {
            let sql_type = D::sql_type_marker(field);
            let nullability = field.nullability();
            let [insert_type, update_type] = D::model_value_types(field);
            ModelField {
                ident: &field.ident,
                column: table.column_type(field),
                column_name: &field.column_name,
                base_type: &field.base_type,
                select_type: field.field_type.to_token_stream(),
                insert_type: quote! {
                    #insert_value<'a, #value<'a>, #insert_type, #sql_type, #nullability>
                },
                update_type: quote! {
                    #update_value<'a, #value<'a>, #update_type, #sql_type, #nullability>
                },
                from_json: D::json_setter(field),
                nullable: field.is_nullable,
                default_fn: field
                    .attrs
                    .default_fn
                    .as_ref()
                    .map(ToTokens::to_token_stream),
                required: !table.has_database_value(field) && field.attrs.default_fn.is_none(),
                writable: D::is_writable(field),
            }
        })
        .collect();
    let [select, partial_select, insert, update] =
        ["Select", "PartialSelect", "Insert", "Update"].map(|prefix| table.model_ident(prefix));
    generate(&Models {
        struct_ident: &table.ident,
        vis: &table.vis,
        select: &select,
        partial_select: &partial_select,
        insert: &insert,
        update: &update,
        value,
        insert_value,
        update_value,
        fields,
    })
}
