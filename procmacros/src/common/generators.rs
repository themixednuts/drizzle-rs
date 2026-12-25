//! Expansions that several macros share.

use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, quote};

/// The `NAME_SCOPE` of a table or view: its schema (empty when it has none)
/// and its name, from its `TABLE_REF`. Tables and views share that scope.
pub fn table_name_scope(struct_ident: &impl ToTokens) -> TokenStream {
    quote! {
        {
            const TABLE: &drizzle::core::TableRef =
                &<#struct_ident as drizzle::core::DrizzleTable>::TABLE_REF;
            ::core::option::Option::Some((
                match TABLE.schema {
                    ::core::option::Option::Some(schema) => schema,
                    ::core::option::Option::None => "",
                },
                TABLE.name,
            ))
        }
    }
}

/// The `NAME_SCOPE` of an item called `name` that belongs to `table`, whose
/// other items of that `kind` have other names.
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub fn name_scope_in_table(kind: &str, table: &impl ToTokens, name: &str) -> TokenStream {
    let mut scope = super::const_sql::ConstSql::from(format!("{kind} on "));
    scope.push_const(quote!(<#table as drizzle::core::DrizzleTable>::QUALIFIED_NAME));
    quote!(::core::option::Option::Some((#scope, #name)))
}

/// Implements `Debug`, `Clone`, `PartialEq` and `Default` for a generated
/// model struct, bounded on its field types instead of required of them.
///
/// `#[derive(..)]` on a struct with concrete field types demands every trait
/// of every field where the struct is defined, so a model with a JSON payload
/// or a custom column type forced those traits onto user types (and each
/// dialect worked around it differently). Here each impl carries
/// `where for<'__drizzle> FieldTy: Trait` bounds. The higher-ranked form keeps
/// rustc from checking the bounds at the definition, so the model gets a
/// trait exactly when all of its field types implement it, and nothing is
/// required of user types.
pub fn model_std_impls(ident: &Ident, fields: &[(&Ident, TokenStream)]) -> TokenStream {
    let names: Vec<&Ident> = fields.iter().map(|(name, _)| *name).collect();
    let types: Vec<&TokenStream> = fields.iter().map(|(_, ty)| ty).collect();

    quote! {
        #[automatically_derived]
        impl ::core::fmt::Debug for #ident
        where
            #(for<'__drizzle> #types: ::core::fmt::Debug,)*
        {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(::core::stringify!(#ident))
                    #(.field(::core::stringify!(#names), &self.#names))*
                    .finish()
            }
        }

        #[automatically_derived]
        impl ::core::clone::Clone for #ident
        where
            #(for<'__drizzle> #types: ::core::clone::Clone,)*
        {
            fn clone(&self) -> Self {
                Self {
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                }
            }
        }

        #[automatically_derived]
        impl ::core::cmp::PartialEq for #ident
        where
            #(for<'__drizzle> #types: ::core::cmp::PartialEq,)*
        {
            fn eq(&self, other: &Self) -> bool {
                true #(&& self.#names == other.#names)*
            }
        }

        #[automatically_derived]
        impl ::core::default::Default for #ident
        where
            #(for<'__drizzle> #types: ::core::default::Default,)*
        {
            fn default() -> Self {
                Self {
                    #(#names: ::core::default::Default::default(),)*
                }
            }
        }
    }
}

/// Refers to the `drizzle::<dialect>::attrs` constant of every key of an
/// attribute, so an editor shows its documentation at the key.
pub fn attr_markers(
    prefix: &str,
    item: &impl quote::IdentFragment,
    module: &TokenStream,
    markers: &[Ident],
) -> TokenStream {
    if markers.is_empty() {
        return TokenStream::new();
    }
    let name = quote::format_ident!("_{}ATTR_MARKERS_{}", prefix, item);
    quote! {
        #[doc(hidden)]
        #[allow(dead_code, non_upper_case_globals)]
        const #name: () = {
            #(let _ = #module::attrs::#markers;)*
        };
    }
}
