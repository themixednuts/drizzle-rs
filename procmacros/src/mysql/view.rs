//! What MySQL adds to the view macro.

use drizzle_migrations::attributes::ViewAttributes;
use drizzle_migrations::attributes::mysql::{Table as TableKeys, View};
use drizzle_types::mysql::ddl::ViewCheckOption;
use proc_macro2::TokenStream;
use quote::quote;

use super::table::MySQL;
use super::variant;
use crate::common::ddl::qualified;
use crate::common::table::{Table, option};
use crate::common::view::{CreateView, ViewDialect};

impl ViewDialect for MySQL {
    type ViewKeys = View;

    fn table_keys(attrs: &ViewAttributes<View>) -> TableKeys {
        TableKeys {
            database: attrs.dialect.database.clone(),
            ..TableKeys::default()
        }
    }

    fn create_view(view: &Table<Self>, attrs: &ViewAttributes<View>) -> CreateView {
        let View {
            database,
            algorithm,
            sql_security,
            check_option,
        } = &attrs.dialect;
        let algorithm =
            algorithm.map_or_else(String::new, |value| format!("ALGORITHM={} ", value.sql()));
        let security = sql_security.map_or_else(String::new, |value| {
            format!("SQL SECURITY {} ", value.sql())
        });
        let name = qualified::<MySQL>(database.as_deref(), &view.name);
        CreateView::Around {
            prefix: format!("CREATE {algorithm}{security}VIEW {name} AS "),
            suffix: check_option.map_or(";", |check_option| match check_option {
                ViewCheckOption::Cascaded => " WITH CASCADED CHECK OPTION;",
                ViewCheckOption::Local => " WITH LOCAL CHECK OPTION;",
            }),
        }
    }

    fn view_impls(view: &Table<Self>, attrs: &ViewAttributes<View>) -> TokenStream {
        let ident = &view.ident;
        let View {
            database: _,
            algorithm,
            sql_security,
            check_option,
        } = &attrs.dialect;
        let algorithm = option(algorithm.map(|value| variant("ViewAlgorithm", &value)));
        let sql_security = option(sql_security.map(|value| variant("ViewSqlSecurity", &value)));
        let check_option = option(check_option.map(|value| variant("ViewCheckOption", &value)));
        quote! {
            impl drizzle::mysql::common::MySQLViewInfo for #ident {
                fn algorithm(&self) -> ::core::option::Option<drizzle::mysql::ViewAlgorithm> {
                    #algorithm
                }
                fn sql_security(
                    &self,
                ) -> ::core::option::Option<drizzle::mysql::ViewSqlSecurity> {
                    #sql_security
                }
                fn check_option(
                    &self,
                ) -> ::core::option::Option<drizzle::mysql::ViewCheckOption> {
                    #check_option
                }
            }
        }
    }
}
