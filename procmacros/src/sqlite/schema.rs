//! What SQLite adds to the schema derive.

use proc_macro2::TokenStream;
use quote::quote;

use super::table::SQLite;
use crate::common::schema::SchemaDialect;

impl SchemaDialect for SQLite {
    fn snapshot(entities: &TokenStream) -> TokenStream {
        quote! {
            drizzle::migrations::Snapshot::Sqlite(
                drizzle::migrations::sqlite::SQLiteSnapshot::from_entities(#entities),
            )
        }
    }
}
