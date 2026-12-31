//! The path of the `const_format` crate, which the generated code uses to join SQL
//! at compile time.
//!
//! A user's crate has it only through `drizzle`, as `::drizzle::const_format`. The
//! dialect crates, whose doc tests also use the macros, cannot depend on `drizzle`
//! and name `::const_format` directly. `proc-macro-crate` reads the `Cargo.toml` to
//! tell them apart.
//!
//! Paths such as `drizzle::core::SQLTable` need no choice: in those doc tests a
//! module named `drizzle` stands in for the crate.

use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::TokenStream;
use quote::quote;

/// The path of `const_format`: its own if the calling crate depends on it, else
/// `drizzle`'s re-export.
pub fn const_format() -> TokenStream {
    if let Ok(found) = crate_name("const_format") {
        return match found {
            FoundCrate::Itself => quote!(::const_format),
            FoundCrate::Name(name) => {
                let ident = syn::Ident::new(&name, proc_macro2::Span::call_site());
                quote!(::#ident)
            }
        };
    }
    if let Ok(FoundCrate::Name(name)) = crate_name("drizzle") {
        let ident = syn::Ident::new(&name, proc_macro2::Span::call_site());
        return quote!(::#ident::const_format);
    }
    quote!(::const_format)
}
