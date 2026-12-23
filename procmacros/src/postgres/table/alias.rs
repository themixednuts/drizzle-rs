use super::column_definitions::generate_custom_comparison_operand_impls;
use crate::common::column_types::aliased_column_type;
use crate::common::table_alias::{self, AliasDialect, AliasField};
use crate::postgres::table::context::MacroContext;
use proc_macro2::TokenStream;

const DIALECT: AliasDialect = AliasDialect {
    prefix: "Postgres",
    column_consts: |_| TokenStream::new(),
    table_consts: |_| TokenStream::new(),
};

/// Generates `Users::alias::<Tag>()` and the aliased types it returns.
pub fn generate_aliased_table(ctx: &MacroContext) -> TokenStream {
    let value = crate::paths::postgres::postgres_value();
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
