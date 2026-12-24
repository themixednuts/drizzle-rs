use super::context::MacroContext;
use crate::common::models::{self, ModelField, Models};
use crate::common::rust_type_to_nullability;
use crate::paths::postgres as postgres_paths;
use crate::postgres::field::IdentityMode;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

/// Generates the `Select`, `PartialSelect`, `Insert` and `Update` models.
pub fn generate_model_definitions(ctx: &MacroContext) -> TokenStream {
    let value = postgres_paths::postgres_value();
    let insert_value = postgres_paths::postgres_insert_value();
    let update_value = postgres_paths::postgres_update_value();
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
                from_json: field.is_json_payload().then(|| {
                    let sql_type = field.sql_type_marker();
                    quote!(#insert_value::json::<#sql_type>)
                }),
                nullable: field.is_nullable,
                default_fn: field.default_fn.as_ref().map(ToTokens::to_token_stream),
                required: !MacroContext::is_field_optional_in_insert(field),
                writable: field.generated_column.is_none()
                    && !matches!(field.identity_mode, Some(IdentityMode::Always)),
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

#[cfg(test)]
mod tests {
    use super::generate_model_definitions;
    use crate::postgres::field::{FieldInfo, GeneratedColumn, IdentityMode, PostgreSQLType};
    use crate::postgres::table::{attributes::TableAttributes, context::MacroContext};
    use std::collections::HashSet;

    fn base_field(name: &str) -> FieldInfo {
        let ident: syn::Ident = syn::parse_str(name).expect("valid ident");
        let vis: syn::Visibility = syn::parse_str("pub").expect("valid visibility");
        let field_type: syn::Type = syn::parse_str("i32").expect("valid type");

        FieldInfo {
            ident,
            vis,
            field_type: field_type.clone(),
            base_type: field_type,
            column_name: name.to_string(),
            sql_definition: format!("\"{name}\" INTEGER"),
            column_type: PostgreSQLType::Integer,
            type_args: Vec::new(),
            dimensions: None,
            flags: HashSet::new(),
            is_nullable: false,
            is_enum: false,
            is_pgenum: false,
            is_json: false,
            is_jsonb: false,
            is_serial: false,
            is_custom_type: false,
            is_generated_identity: false,
            identity_mode: None,
            identity_options: Default::default(),
            generated_column: None,
            default: None,
            default_fn: None,
            check_constraint: None,
            foreign_key: None,
            relation_name: None,
            many_to_many_name: None,
            has_default: false,
            marker_exprs: Vec::new(),
            constraint: crate::common::Constraint::None,
            collate: None,
            comment: None,
        }
    }

    #[test]
    fn generated_and_identity_fields_are_optional_for_insert_constructor() {
        let mut identity_always = base_field("identity_always");
        identity_always.is_generated_identity = true;
        identity_always.identity_mode = Some(IdentityMode::Always);

        let mut identity_by_default = base_field("identity_by_default");
        identity_by_default.is_generated_identity = true;
        identity_by_default.identity_mode = Some(IdentityMode::ByDefault);

        let mut generated = base_field("computed_value");
        generated.generated_column = Some(GeneratedColumn {
            expression: "identity_by_default + 1".to_string(),
            stored: true,
        });

        let required = base_field("required_value");

        assert!(MacroContext::is_field_optional_in_insert(&identity_always));
        assert!(MacroContext::is_field_optional_in_insert(
            &identity_by_default
        ));
        assert!(MacroContext::is_field_optional_in_insert(&generated));
        assert!(!MacroContext::is_field_optional_in_insert(&required));
    }

    #[test]
    fn models_omit_setters_for_fields_the_database_writes() {
        let struct_ident: syn::Ident = syn::parse_str("GeneratedUsers").expect("valid ident");
        let struct_vis: syn::Visibility = syn::parse_str("pub").expect("valid visibility");

        let mut identity_always = base_field("identity_always");
        identity_always.is_generated_identity = true;
        identity_always.identity_mode = Some(IdentityMode::Always);

        let mut identity_by_default = base_field("identity_by_default");
        identity_by_default.is_generated_identity = true;
        identity_by_default.identity_mode = Some(IdentityMode::ByDefault);

        let mut generated = base_field("computed_value");
        generated.generated_column = Some(GeneratedColumn {
            expression: "identity_by_default + 1".to_string(),
            stored: true,
        });

        let regular = base_field("regular_value");
        let fields = vec![identity_always, identity_by_default, generated, regular];
        let attrs = TableAttributes {
            name: None,
            schema: None,
            unlogged: false,
            temporary: false,
            inherits: None,
            tablespace: None,
            rls: false,
            composite_foreign_keys: Vec::new(),
            unique_constraints: Vec::new(),
            check_constraints: Vec::new(),
            primary_key_name: None,
            marker_exprs: Vec::new(),
        };

        let ctx = MacroContext {
            struct_ident: &struct_ident,
            struct_vis: &struct_vis,
            table_name: "generated_users".to_string(),
            table_comment: None,
            field_infos: &fields,
            select_model_ident: syn::parse_str("SelectGeneratedUsers").expect("valid ident"),
            select_model_partial_ident: syn::parse_str("SelectGeneratedUsersPartial")
                .expect("valid ident"),
            insert_model_ident: syn::parse_str("InsertGeneratedUsers").expect("valid ident"),
            update_model_ident: syn::parse_str("UpdateGeneratedUsers").expect("valid ident"),
            is_composite_pk: false,
            attrs: &attrs,
        };

        let tokens = generate_model_definitions(&ctx).to_string();
        assert!(!tokens.contains("with_identity_always"));
        assert!(tokens.contains("with_identity_by_default"));
        assert!(!tokens.contains("with_computed_value"));
        assert!(tokens.contains("with_regular_value"));
        assert!(tokens.contains("regular_value : impl"));
        assert!(!tokens.contains("identity_always : impl"));
        assert!(!tokens.contains("computed_value : impl"));
    }
}
