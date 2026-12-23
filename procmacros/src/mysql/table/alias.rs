use super::column_definitions::generate_custom_comparison_operand_impls;
use crate::common::column_types::aliased_column_type;
use crate::common::table_alias::{self, AliasDialect, AliasField};
use crate::mysql::table::context::MacroContext;
use proc_macro2::TokenStream;
use quote::quote;

const DIALECT: AliasDialect = AliasDialect {
    prefix: "MySQL",
    column_consts: |column| {
        quote! {
            const DDL_NAME: &'static str = <#column as MySQLColumn<'a>>::DDL_NAME;
            const AUTO_INCREMENT: bool = <#column as MySQLColumn<'a>>::AUTO_INCREMENT;
            const CHARSET: Option<&'static str> = <#column as MySQLColumn<'a>>::CHARSET;
            const COLLATE: Option<&'static str> = <#column as MySQLColumn<'a>>::COLLATE;
        }
    },
    table_consts: |table| {
        quote! {
            const DDL_QUALIFIED_NAME: &'static str =
                <#table as MySQLTable<'a>>::DDL_QUALIFIED_NAME;
        }
    },
};

/// Generates `Users::alias::<Tag>()` and the aliased types it returns.
pub fn generate_aliased_table(ctx: &MacroContext) -> TokenStream {
    let value = quote!(MySQLValue);
    let fields: Vec<_> = ctx
        .field_infos
        .iter()
        .map(|field| AliasField {
            ident: &field.ident,
            operand_impls: generate_custom_comparison_operand_impls(
                field,
                &aliased_column_type(ctx.struct_ident, &field.ident),
                &value,
            ),
        })
        .collect();
    table_alias::generate_aliased_table(&DIALECT, ctx.struct_ident, ctx.struct_vis, &fields)
}
