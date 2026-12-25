//! What PostgreSQL adds to the schema derive.

use proc_macro2::TokenStream;
use quote::quote;

use super::table::Postgres;
use crate::common::schema::SchemaDialect;

impl SchemaDialect for Postgres {
    fn snapshot(entities: &TokenStream) -> TokenStream {
        quote! {
            drizzle::migrations::Snapshot::Postgres(
                drizzle::migrations::postgres::PostgresSnapshot::from_entities(#entities),
            )
        }
    }
}
