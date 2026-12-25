//! The MySQL macros.

pub mod r#enum;
pub mod index;
pub mod schema;
pub mod table;
mod view;

pub use table::MySQL;

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;

/// `value` as a string literal.
fn string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

/// The path in `drizzle::mysql` of `value`, a variant without fields of the
/// enum `name`.
fn variant(name: &str, value: &impl std::fmt::Debug) -> TokenStream {
    let name = Ident::new(name, Span::call_site());
    let variant = Ident::new(&format!("{value:?}"), Span::call_site());
    quote!(drizzle::mysql::#name::#variant)
}
