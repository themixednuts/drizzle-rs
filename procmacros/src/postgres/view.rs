//! What PostgreSQL adds to the view macro.

use drizzle_migrations::attributes::ViewAttributes;
use drizzle_migrations::attributes::postgres::{Table as TableKeys, View};
use proc_macro2::TokenStream;
use quote::quote;

use super::table::Postgres;
use crate::common::ddl::{qualified, quoted};
use crate::common::table::{Table, option};
use crate::common::view::{CreateView, ViewDialect};

impl ViewDialect for Postgres {
    type ViewKeys = View;

    fn table_keys(attrs: &ViewAttributes<View>) -> TableKeys {
        TableKeys {
            schema: attrs.dialect.schema.clone(),
            ..TableKeys::default()
        }
    }

    fn create_view(view: &Table<Self>, attrs: &ViewAttributes<View>) -> CreateView {
        let View {
            schema,
            materialized,
            with_options,
            with_no_data,
            using,
            tablespace,
        } = &attrs.dialect;
        if with_options.is_some() {
            return CreateView::Runtime(quote! {
                drizzle::postgres::schema::create_view_sql(&Self::new())
            });
        }
        let kind = if *materialized { "MATERIALIZED " } else { "" };
        let name = qualified::<Postgres>(schema.as_deref(), &view.name);
        let mut prefix = format!("CREATE {kind}VIEW {name}");
        if let Some(method) = using {
            prefix.push_str(&format!(" USING {method}"));
        }
        if let Some(tablespace) = tablespace {
            prefix.push_str(&format!(" TABLESPACE {}", quoted::<Postgres>(tablespace)));
        }
        prefix.push_str(" AS ");
        CreateView::Around {
            prefix,
            suffix: if *with_no_data { " WITH NO DATA;" } else { ";" },
        }
    }

    fn view_impls(view: &Table<Self>, attrs: &ViewAttributes<View>) -> TokenStream {
        let ident = &view.ident;
        let View {
            schema: _,
            materialized,
            with_options,
            with_no_data,
            using,
            tablespace,
        } = &attrs.dialect;
        let with_options = option(with_options.as_ref());
        let using = option(using.as_ref());
        let tablespace = option(tablespace.as_ref());
        let materialized_view = materialized
            .then(|| quote!(impl drizzle::postgres::common::MaterializedView for #ident {}));
        quote! {
            impl drizzle::postgres::common::PostgresViewInfo for #ident {
                fn is_materialized(&self) -> bool {
                    #materialized
                }
                fn with_options(
                    &self,
                ) -> ::core::option::Option<drizzle::ddl::postgres::ddl::ViewWithOptionDef> {
                    #with_options
                }
                fn with_no_data(&self) -> bool {
                    #with_no_data
                }
                fn using_clause(&self) -> ::core::option::Option<&'static str> {
                    #using
                }
                fn tablespace(&self) -> ::core::option::Option<&'static str> {
                    #tablespace
                }
            }
            #materialized_view
        }
    }
}
