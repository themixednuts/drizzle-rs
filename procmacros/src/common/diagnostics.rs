//! Checks of schema structs.

use super::table::TableDialect;

/// Rejects `#[derive(Clone | Copy | Debug | Default)]` beside a schema derive,
/// which implements those traits itself (a second impl is E0119).
///
/// A derive macro sees the other `#[derive]` attributes of its item, but not
/// the traits listed beside it in its own attribute; the derive's docs cover
/// that case.
pub fn reject_schema_trait_derives(input: &syn::DeriveInput, derive: &str) -> syn::Result<()> {
    for attr in &input.attrs {
        if !attr.path().is_ident("derive") {
            continue;
        }
        let Ok(paths) = attr.parse_args_with(
            syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
        ) else {
            continue;
        };
        for path in paths {
            let Some(name) = path
                .segments
                .last()
                .map(|segment| segment.ident.to_string())
            else {
                continue;
            };
            if matches!(name.as_str(), "Clone" | "Copy" | "Debug" | "Default") {
                return Err(syn::Error::new_spanned(
                    path,
                    format!(
                        "`{derive}` already implements `{name}` for the schema; remove it from this derive"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// A compile error at every schema field whose type an earlier field already
/// has: the schema would create that table, index or enum twice.
pub fn duplicate_schema_fields(fields: &[(&syn::Ident, &syn::Type)]) -> proc_macro2::TokenStream {
    let mut seen: Vec<(String, &syn::Ident)> = Vec::new();
    let mut errors = proc_macro2::TokenStream::new();
    for (field, ty) in fields {
        let key = quote::quote!(#ty).to_string();
        if let Some((_, first)) = seen.iter().find(|(seen, _)| *seen == key) {
            let msg = format!(
                "`{}` is already in this schema as `{first}`; list each table, index and enum once",
                key.replace(' ', "")
            );
            errors.extend(quote::quote_spanned! {syn::spanned::Spanned::span(ty)=>
                ::core::compile_error!(#msg);
            });
        } else {
            seen.push((key, field));
        }
    }
    errors
}

/// A compile-time check that no two schema items claim one name in one scope
/// (`SQLSchema::NAME_SCOPE`), such as two index structs both named
/// `users_email_idx`. The database would reject the second `CREATE`.
pub fn schema_name_check<D: TableDialect>(
    schema: &syn::Ident,
    fields: &[(&syn::Ident, &syn::Type)],
) -> proc_macro2::TokenStream {
    let schema_type = D::schema_type();
    let value_type = D::value_type();
    let types = fields.iter().map(|(_, ty)| ty);
    let messages = fields.iter().map(|(field, ty)| {
        format!(
            "`{field}` ({}) in `{schema}` has the same SQL name as an earlier item; give one \
             of them another `name`",
            quote::quote!(#ty).to_string().replace(' ', "")
        )
    });
    quote::quote! {
        const _: () = {
            const NAMES: &[::core::option::Option<(&str, &str)>] = &[
                #(<#types as drizzle::core::SQLSchema<'static, #schema_type, #value_type<'static>>>::NAME_SCOPE,)*
            ];
            const MESSAGES: &[&str] = &[#(#messages),*];
            if let ::core::option::Option::Some(index) = drizzle::core::first_duplicate_name(NAMES) {
                ::core::panic!("{}", MESSAGES[index]);
            }
        };
    }
}
