//! Where a table's or view's generated column types live.
//!
//! `#[SQLiteTable] struct Users { id: i64, name: String }` puts one unit
//! struct per column in a module named after the table in snake case:
//! `users::Id` and `users::Name`. The same module holds the alias columns
//! (`users::AliasedName`) and the insert model's typestate markers
//! (`users::NameSet`, `users::NameNotSet`).
//!
//! These names used to sit beside the table as `UsersName`, where a column
//! could collide with the user's own types: `User.role` generated `UserRole`,
//! the natural name for the enum that column stores.
//!
//! Only the struct definitions go inside the module. Their impls stay beside
//! the table and name them by path, because a table declared inside a
//! function body is invisible to a nested module.
//!
//! Every name here takes the table's span, as the flat names did, so
//! diagnostics about a column still point at the table.

use heck::{ToSnakeCase, ToUpperCamelCase};
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use std::fmt::Display;
use syn::ext::IdentExt;

/// The module holding `table`'s column types: its name in snake case, raw or
/// suffixed when that is a keyword.
pub fn columns_module(table: &Ident) -> Ident {
    let name = table.unraw().to_string().to_snake_case();
    if syn::parse_str::<Ident>(&name).is_ok() {
        return Ident::new(&name, table.span());
    }
    match name.as_str() {
        // Keywords that can't be raw identifiers.
        "crate" | "self" | "super" => format_ident!("{}_", name, span = table.span()),
        _ => Ident::new_raw(&name, table.span()),
    }
}

/// The field's name in upper camel case, as every generated per-column type
/// spells it.
fn pascal(field: &impl Display) -> String {
    let field = field.to_string();
    field
        .strip_prefix("r#")
        .unwrap_or(&field)
        .to_upper_camel_case()
}

/// The column type's name inside `table`'s module: `Name` for `name`.
pub fn column_type_name(table: &Ident, field: &impl Display) -> Ident {
    match pascal(field).as_str() {
        // `self_` would name its column `Self`.
        "Self" => format_ident!("Self_", span = table.span()),
        name => Ident::new(name, table.span()),
    }
}

/// The path to a column type from beside its table: `users::Name`.
pub fn column_type(table: &Ident, field: &impl Display) -> TokenStream {
    let module = columns_module(table);
    let name = column_type_name(table, field);
    quote!(#module::#name)
}

/// The alias column type's name inside the module: `AliasedName`.
pub fn aliased_column_type_name(table: &Ident, field: &impl Display) -> Ident {
    format_ident!("Aliased{}", pascal(field), span = table.span())
}

/// The path to an alias column type: `users::AliasedName`.
pub fn aliased_column_type(table: &Ident, field: &impl Display) -> TokenStream {
    let module = columns_module(table);
    let name = aliased_column_type_name(table, field);
    quote!(#module::#name)
}

fn set_marker_name(table: &Ident, field: &impl Display) -> Ident {
    format_ident!("{}Set", pascal(field), span = table.span())
}

fn not_set_marker_name(table: &Ident, field: &impl Display) -> Ident {
    format_ident!("{}NotSet", pascal(field), span = table.span())
}

/// The insert model's marker for a field that has been set: `users::NameSet`.
pub fn set_marker(table: &Ident, field: &impl Display) -> TokenStream {
    let module = columns_module(table);
    let name = set_marker_name(table, field);
    quote!(#module::#name)
}

/// The insert model's marker for a field not set yet: `users::NameNotSet`.
pub fn not_set_marker(table: &Ident, field: &impl Display) -> TokenStream {
    let module = columns_module(table);
    let name = not_set_marker_name(table, field);
    quote!(#module::#name)
}

/// A name for the generic parameter that stands for `field`'s insert state
/// in the `with_*` setters. It must not be a type the user could name: the
/// setter's signature also spells the field's own type, which a parameter
/// named `UserRole` would capture.
pub fn insert_state_param(table: &Ident, field: &impl Display) -> Ident {
    format_ident!("__{}", pascal(field), span = table.span())
}

/// `vis`, the table's visibility, spelled from inside the column module.
///
/// A column type must be nominally no more visible than its table: its trait
/// impls name the table (`type Table = Users`), and a `pub` type there would
/// put a private table in a public interface. Restricted visibilities that
/// count from the current module need one more `super`.
fn visibility_one_level_down(vis: &syn::Visibility) -> TokenStream {
    match vis {
        syn::Visibility::Public(_) => quote!(pub),
        syn::Visibility::Inherited => quote!(pub(super)),
        syn::Visibility::Restricted(restricted) => {
            let path = &restricted.path;
            match path
                .segments
                .first()
                .map(|segment| segment.ident.to_string())
                .as_deref()
            {
                Some("self") => {
                    let rest = path.segments.iter().skip(1);
                    quote!(pub(in super #(::#rest)*))
                }
                Some("super") => quote!(pub(in super::#path)),
                _ => quote!(#vis),
            }
        }
    }
}

/// The module itself, with every per-column struct of `table`.
///
/// The module carries the table's visibility. The column and alias types
/// inside are as visible as the table (see [`visibility_one_level_down`]).
/// The insert markers are `pub`: the insert model is always `pub` and names
/// them in its default type parameter, and they name nothing private.
/// `field`'s name as the const argument of `drizzle::core::NamedColumn`: its
/// 64-bit FNV-1a hash.
///
/// A `FromRow` derive knows a column only as `Users::name`, a value whose type
/// it cannot name (the module `users` need not be in scope there). It looks
/// the type up on `Users` through this key.
pub fn field_key(field: &Ident) -> u64 {
    field
        .unraw()
        .to_string()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Type-level SQL name used to compare scope entries (see `drizzle_core::scope`).
fn sql_name_key(sql_identity: &str) -> TokenStream {
    const NIBBLES: [&str; 16] = [
        "H0", "H1", "H2", "H3", "H4", "H5", "H6", "H7", "H8", "H9", "HA", "HB", "HC", "HD", "HE",
        "HF",
    ];
    sql_identity
        .bytes()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .fold(quote!(drizzle::core::Nil), |tail, nibble| {
            let nibble = quote::format_ident!("{}", NIBBLES[usize::from(nibble)]);
            quote!(drizzle::core::Cons<drizzle::core::scope::name::#nibble, #tail>)
        })
}

/// `sql_identity` is the table's SQL name, schema-qualified when it has one.
pub fn generate_columns_module(
    table: &Ident,
    vis: &syn::Visibility,
    fields: &[&Ident],
    sql_identity: &str,
) -> TokenStream {
    let name_key = sql_name_key(sql_identity);
    let module = columns_module(table);
    let doc = format!(" Column types of `{table}`.");
    let item_vis = visibility_one_level_down(vis);
    let items = fields.iter().map(|field| {
        let column = column_type_name(table, field);
        let aliased = aliased_column_type_name(table, field);
        let set = set_marker_name(table, field);
        let not_set = not_set_marker_name(table, field);
        quote! {
            #[derive(Debug, Clone, Copy, Default, PartialOrd, Ord, Eq, PartialEq, Hash)]
            #item_vis struct #column;

            /// A column of an aliased source, tagged with the alias type.
            #item_vis struct #aliased<Tag> {
                pub(super) alias: &'static str,
                pub(super) _tag: ::core::marker::PhantomData<fn() -> Tag>,
            }

            impl<Tag> ::core::clone::Clone for #aliased<Tag> {
                fn clone(&self) -> Self {
                    *self
                }
            }

            impl<Tag> ::core::marker::Copy for #aliased<Tag> {}

            impl<Tag> ::core::default::Default for #aliased<Tag> {
                fn default() -> Self {
                    Self { alias: "", _tag: ::core::marker::PhantomData }
                }
            }

            impl<Tag> ::core::fmt::Debug for #aliased<Tag> {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    f.debug_struct(stringify!(#aliased)).field("alias", &self.alias).finish()
                }
            }

            impl<Tag> ::core::cmp::PartialEq for #aliased<Tag> {
                fn eq(&self, other: &Self) -> bool {
                    self.alias == other.alias
                }
            }

            impl<Tag> ::core::cmp::Eq for #aliased<Tag> {}

            impl<Tag> ::core::hash::Hash for #aliased<Tag> {
                fn hash<H: ::core::hash::Hasher>(&self, state: &mut H) {
                    self.alias.hash(state);
                }
            }

            pub struct #set;
            pub struct #not_set;
        }
    });
    let alias = format_ident!("{}Alias", table);
    let column_list = |column: &dyn Fn(&Ident) -> TokenStream| {
        fields
            .iter()
            .rev()
            .fold(quote!(drizzle::core::Nil), |tail, field| {
                let column = column(field);
                quote!(drizzle::core::Cons<#column, #tail>)
            })
    };
    let columns = column_list(&|field| column_type(table, field));
    let aliased_columns = column_list(&|field| {
        let column = aliased_column_type(table, field);
        quote!(#column<Tag>)
    });
    let named_columns = fields.iter().map(|field| {
        let key = field_key(field);
        let column = column_type(table, field);
        let aliased = aliased_column_type(table, field);
        quote! {
            impl drizzle::core::scope::NamedColumn<#key> for #table {
                type Column = #column;
            }
            impl<Tag: drizzle::core::Tag> drizzle::core::scope::NamedColumn<#key> for #alias<Tag> {
                type Column = #aliased<Tag>;
            }
        }
    });
    quote! {
        #[doc = #doc]
        #[allow(non_camel_case_types, dead_code)]
        #vis mod #module {
            #(#items)*
        }

        // A table or view used as an expression (`returning(table)`) reads itself.
        impl drizzle::core::expr::ExprSources for #table {
            type Sources = drizzle::core::Src<Self>;
        }

        // Scope entries for tables and views compare by SQL name.
        impl drizzle::core::ScopeEntry for #table {
            type Key = drizzle::core::scope::TableKey<#name_key, Self>;
            type Nullable = drizzle::core::expr::NonNull;
            type Sources = ();
        }

        impl drizzle::core::scope::SourceColumns for #table {
            type Columns = #columns;
            type Owner = Self;
        }

        impl<Tag: drizzle::core::Tag> drizzle::core::scope::SourceColumns for #alias<Tag> {
            type Columns = #aliased_columns;
            type Owner = Self;
        }

        #(#named_columns)*
    }
}
