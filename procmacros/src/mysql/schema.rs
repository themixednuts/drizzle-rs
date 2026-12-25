//! What MySQL adds to the schema derive.

use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use super::table::MySQL;
use crate::common::schema::SchemaDialect;
use crate::common::table::TableDialect;

impl SchemaDialect for MySQL {
    fn snapshot(entities: &TokenStream) -> TokenStream {
        quote! {{
            let entities = drizzle::migrations::mysql::MySQLDDL::try_from_entities(#entities)
                .expect("MySQLSchema must use one database scope with complete table references")
                .to_entities();
            drizzle::migrations::Snapshot::MySQL(
                drizzle::migrations::mysql::MySQLSnapshot::from_entities(entities),
            )
        }}
    }

    // MySQL's differ writes every foreign key as a separate statement and
    // names the database of none, so the schema runs the items' own.
    fn create_statements(types: &[&Type]) -> TokenStream {
        let schema_type = Self::schema_type();
        let value = Self::value_type();
        let items = types.iter().map(|ty| {
            let item = quote!(<#ty as drizzle::core::SQLSchema<'_, #schema_type, #value<'_>>>);
            quote!((#item::TYPE, #item::SQL))
        });
        quote! {
            fn create_statements(
                &self,
            ) -> ::core::result::Result<
                drizzle::core::alloc::vec::Vec<drizzle::core::alloc::string::String>,
                drizzle::migrations::MigrationError,
            > {
                drizzle::mysql::schema::create_statements(&[#(#items),*])
                    .map_err(drizzle::migrations::MigrationError::ConfigError)
            }
        }
    }
}
