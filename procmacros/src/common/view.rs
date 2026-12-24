//! What a view attribute says about the view's `SELECT`, shared by every
//! dialect's view macro.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::{Expr, Ident, LitStr, Result};

use super::view_query::{self, ViewQuery};
use crate::paths::{core as core_paths, std as std_paths};

/// The `SELECT` of a view.
pub enum ViewDefinition {
    /// `DEFINITION = "SELECT ..."`.
    Literal(String),
    /// `DEFINITION = <expression>`, any SQL value, rendered at run time.
    Expr(Expr),
    /// `query(...)`, rendered to a constant.
    Query(ViewQuery),
}

/// The tokens a view's impls take from its definition.
pub struct DefinitionTokens {
    /// The `SELECT` when it is constant. `None` for an expression, and for an
    /// existing view that states none.
    select: Option<TokenStream>,
    /// The value of `VIEW_DEFINITION_SQL`; empty when there is no constant.
    pub const_sql: TokenStream,
    /// The body of `SQLView::definition`.
    definition: TokenStream,
    /// The body of `SQLViewInfo::definition_sql`.
    pub definition_sql: TokenStream,
    /// Checks a `query(...)` definition against the view's columns.
    pub validation: Option<TokenStream>,
}

impl DefinitionTokens {
    pub fn new(
        definition: Option<&ViewDefinition>,
        columns: &[String],
        dialect: view_query::Dialect,
        schema_type: &TokenStream,
        value: &TokenStream,
    ) -> Result<Self> {
        let sql = core_paths::sql();
        let cow = std_paths::cow();
        let (select, validation) = match definition {
            Some(ViewDefinition::Literal(select)) => (
                Some(LitStr::new(select, Span::call_site()).into_token_stream()),
                None,
            ),
            Some(ViewDefinition::Query(query)) => (
                Some(view_query::generate_const_sql(query, columns, dialect)),
                Some(view_query::generate_validation(
                    query,
                    columns.len(),
                    dialect,
                )?),
            ),
            Some(ViewDefinition::Expr(_)) | None => (None, None),
        };
        let (definition, definition_sql) = if let Some(ViewDefinition::Expr(expr)) = definition {
            let to_sql = core_paths::to_sql();
            let sql_view = core_paths::sql_view();
            (
                quote!(#to_sql::to_sql(&#expr)),
                quote! {{
                    // A view body cannot take bound parameters, so values the
                    // definition binds are written as literals.
                    let definition =
                        <Self as #sql_view<'_, #schema_type, #value<'_>>>::definition(self);
                    #cow::Owned(definition.inline_sql().unwrap_or_else(|| definition.sql()))
                }},
            )
        } else {
            (
                quote!(#sql::raw(Self::VIEW_DEFINITION_SQL)),
                quote!(#cow::Borrowed(Self::VIEW_DEFINITION_SQL)),
            )
        };
        Ok(Self {
            const_sql: select.clone().unwrap_or_else(|| quote!("")),
            select,
            definition,
            definition_sql,
            validation,
        })
    }

    /// `prefix`, the `SELECT` and `suffix` as one constant, or an empty string
    /// when the `SELECT` is only known at run time.
    pub fn create_sql(&self, prefix: &str, suffix: &str) -> TokenStream {
        self.select.as_ref().map_or_else(
            || quote!(""),
            |select| {
                let const_format = super::paths::const_format();
                quote!(#const_format::concatcp!(#prefix, #select, #suffix))
            },
        )
    }

    /// The `SQLView` impl.
    pub fn sql_view_impl(
        &self,
        view: &Ident,
        schema_type: &TokenStream,
        value: &TokenStream,
        is_existing: bool,
    ) -> TokenStream {
        let sql = core_paths::sql();
        let sql_view = core_paths::sql_view();
        let definition = &self.definition;
        quote! {
            impl<'a> #sql_view<'a, #schema_type, #value<'a>> for #view {
                fn definition(&self) -> #sql<'a, #value<'a>> {
                    #definition
                }

                fn is_existing(&self) -> bool {
                    #is_existing
                }
            }
        }
    }
}
