//! `#[SQLiteView]`, `#[PostgresView]` and `#[MySQLView]`.
//!
//! A view has the columns and models of a [`Table`], and the `SELECT` that
//! defines it.

use drizzle_migrations::attributes::{TableAttributes, ViewAttributes, ViewKeys, ViewSelect};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{DeriveInput, Result};

use super::generators::{attr_markers, table_name_scope};
use super::table::{Table, TableDialect, TableKeys, named_fields, struct_attrs, table_ref};
use super::view_query::ViewQuery;

/// What a dialect adds to the view macro.
pub trait ViewDialect: TableDialect {
    type ViewKeys: ViewKeys;

    /// The table attributes that say which schema the view is in.
    fn table_keys(attrs: &ViewAttributes<Self::ViewKeys>) -> TableKeys<Self>;
    fn create_view(view: &Table<Self>, attrs: &ViewAttributes<Self::ViewKeys>) -> CreateView;
    /// Other impls for the view.
    fn view_impls(_view: &Table<Self>, _attrs: &ViewAttributes<Self::ViewKeys>) -> TokenStream {
        TokenStream::new()
    }
}

/// The `CREATE VIEW` statement.
pub enum CreateView {
    /// The text before and after the `SELECT`.
    Around {
        prefix: String,
        suffix: &'static str,
    },
    /// An expression with the whole statement, which depends on more than the
    /// `SELECT` that only the expansion knows.
    #[cfg_attr(not(feature = "postgres"), allow(dead_code))]
    Runtime(TokenStream),
}

impl CreateView {
    /// `SQLSchema::SQL`, which is empty if the statement is not a constant, and
    /// the body of `ddl_sql`.
    fn into_exprs(self, select: Option<&TokenStream>, sql: &TokenStream) -> [TokenStream; 2] {
        let empty = quote!("");
        match (self, select) {
            (Self::Runtime(statement), _) => [empty, statement],
            (Self::Around { prefix, suffix }, Some(select)) => {
                let const_format = super::paths::const_format();
                [
                    quote!(#const_format::concatcp!(#prefix, #select, #suffix)),
                    quote!(drizzle::core::alloc::borrow::ToOwned::to_owned(#sql)),
                ]
            }
            (Self::Around { prefix, suffix }, None) => [
                empty,
                quote! {
                    drizzle::core::alloc::format!(
                        "{}{}{}",
                        #prefix,
                        <Self as drizzle::core::SQLViewInfo>::definition_sql(&Self::new()),
                        #suffix,
                    )
                },
            ],
        }
    }
}

/// Expands the view attribute.
pub fn expand<D: ViewDialect>(
    input: &DeriveInput,
    attrs: &ViewAttributes<D::ViewKeys>,
) -> Result<TokenStream> {
    let macro_name = format!("{}View", D::PREFIX);
    let struct_attrs = struct_attrs(input, &macro_name)?;
    let mut view = Table::<D>::new(
        input,
        attrs.name.as_ref(),
        named_fields(input, &macro_name)?,
        TableAttributes {
            dialect: D::table_keys(attrs),
            ..TableAttributes::default()
        },
    )?;
    // No constraint keeps a view's column unique, so grouping by it does not
    // cover the others.
    for field in &mut view.fields {
        field.is_sole_primary_key = false;
    }

    let ident = &view.ident;
    let name = &view.name;
    let schema_type = D::schema_type();
    let value = D::value_type();
    let columns_and_models = view.columns_and_models(&struct_attrs)?;
    let sql_table_impls = view.sql_table_impls();
    let drizzle_table_impl = table_ref::view_impl(&view);
    let name_scope = table_name_scope(ident);
    let markers = attr_markers("VIEW_", ident, &D::module(), &attrs.markers);
    let view_impls = D::view_impls(&view, attrs);
    let is_existing = attrs.existing;

    let select = Select::new(&view, attrs.select.as_ref())?;
    let select_sql = select.sql.clone().unwrap_or_else(|| quote!(""));
    let validation = &select.validation;
    let definition = select.definition();
    let definition_sql = select.definition_sql(&schema_type, &value);
    let sql = quote!(<Self as drizzle::core::SQLSchema<'_, #schema_type, #value<'_>>>::SQL);
    let [create_view, ddl_sql] = if attrs.existing {
        [
            quote!(""),
            quote!(drizzle::core::alloc::string::String::new()),
        ]
    } else {
        D::create_view(&view, attrs).into_exprs(select.sql.as_ref(), &sql)
    };

    let ddl_sql = view.unless_column(
        "ddl_sql",
        quote! {
            /// The view's `CREATE VIEW` statement. Empty if the view exists
            /// already.
            #[must_use]
            pub fn ddl_sql() -> drizzle::core::alloc::string::String {
                #ddl_sql
            }
        },
    );

    Ok(quote! {
        #markers
        #columns_and_models

        impl #ident {
            /// The view's name in the database.
            pub const VIEW_NAME: &'static str = #name;
            /// The view's `SELECT`. Empty if it is only known at run time.
            pub const VIEW_DEFINITION_SQL: &'static str = #select_sql;

            #ddl_sql
        }

        impl<'a> drizzle::core::SQLSchema<'a, #schema_type, #value<'a>> for #ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type = {
                static VIEW: #ident = #ident::new();
                #schema_type::View(&VIEW)
            };
            const SQL: &'static str = #create_view;
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #name_scope;
        }
        impl drizzle::core::SchemaItemTables for #ident {
            type Tables = drizzle::core::Nil;
        }
        impl<'a> drizzle::core::SQLView<'a, #schema_type, #value<'a>> for #ident {
            fn definition(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                #definition
            }

            fn is_existing(&self) -> bool {
                #is_existing
            }
        }
        impl drizzle::core::SQLViewInfo for #ident {
            fn definition_sql(&self) -> drizzle::core::alloc::borrow::Cow<'static, str> {
                #definition_sql
            }

            fn is_existing(&self) -> bool {
                #is_existing
            }
        }
        #sql_table_impls
        #drizzle_table_impl
        #view_impls
        #validation
    })
}

/// The `SELECT` of a view.
struct Select<'a> {
    /// A constant expression, unless it is only known at run time or the view
    /// exists already.
    sql: Option<TokenStream>,
    /// The expression of a `SELECT` known at run time.
    expr: Option<&'a syn::Expr>,
    /// Checks a `query(...)` against the view's columns.
    validation: TokenStream,
}

impl<'a> Select<'a> {
    fn new<D: TableDialect>(view: &Table<D>, select: Option<&'a ViewSelect>) -> Result<Self> {
        let mut validation = TokenStream::new();
        let (sql, expr) = match select {
            None => (None, None),
            Some(ViewSelect::SQL(select)) => (Some(quote!(#select)), None),
            Some(ViewSelect::Expr(expr)) => (None, Some(&**expr)),
            Some(ViewSelect::Query(query)) => {
                let query: ViewQuery = syn::parse2(query.clone())?;
                let columns: Vec<_> = view
                    .fields
                    .iter()
                    .map(|field| field.column_name.clone())
                    .collect();
                validation = query.check::<D>();
                (Some(query.sql::<D>(&columns)?.into_token_stream()), None)
            }
        };
        Ok(Self {
            sql,
            expr,
            validation,
        })
    }

    /// The body of `SQLView::definition`.
    fn definition(&self) -> TokenStream {
        self.expr.map_or_else(
            || quote!(drizzle::core::SQL::raw(Self::VIEW_DEFINITION_SQL)),
            |expr| quote!(drizzle::core::ToSQL::to_sql(&#expr)),
        )
    }

    /// The body of `SQLViewInfo::definition_sql`.
    fn definition_sql(&self, schema_type: &TokenStream, value: &TokenStream) -> TokenStream {
        if self.expr.is_none() {
            return quote!(drizzle::core::alloc::borrow::Cow::Borrowed(
                Self::VIEW_DEFINITION_SQL
            ));
        }
        quote! {
            // A view cannot have bound parameters, so their values are written
            // as literals.
            let definition =
                <Self as drizzle::core::SQLView<'_, #schema_type, #value<'_>>>::definition(self);
            drizzle::core::alloc::borrow::Cow::Owned(
                definition.inline_sql().unwrap_or_else(|| definition.sql()),
            )
        }
    }
}
