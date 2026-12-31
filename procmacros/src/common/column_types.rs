//! Where a table's or view's generated column types live.
//!
//! `#[SQLiteTable] struct Users { id: i64, name: String }` puts one unit
//! struct per column in a module named after the table in snake case:
//! `users::Id` and `users::Name`. A column of an alias of the table has the same
//! type with another source: `users::Id<AliasKey<U>>`.
//!
//! In a module, the names cannot collide with the user's own types: beside the
//! table, `User.role` would have to be something like `UserRole`, the natural name
//! of the enum that the column stores.
//!
//! Only the struct definitions go inside the module. Their impls stay beside
//! the table and name them by path, because a table declared inside a
//! function body is invisible to a nested module.
//!
//! Every name here takes the table's span, so diagnostics about a column still point at the table.

use drizzle_migrations::attributes::type_name;
use heck::ToSnakeCase;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use syn::ext::IdentExt;

/// The module holding `table`'s column types: its name in snake case, raw or
/// suffixed when that is a keyword.
pub fn columns_module(table: &Ident) -> Ident {
    escape_keyword(&table.unraw().to_string().to_snake_case(), table.span())
}

/// The identifier `name`, raw or suffixed when it is a keyword.
pub fn escape_keyword(name: &str, span: Span) -> Ident {
    if syn::parse_str::<Ident>(name).is_ok() {
        return Ident::new(name, span);
    }
    match name {
        // Keywords that can't be raw identifiers.
        "crate" | "self" | "super" => format_ident!("{name}_", span = span),
        _ => Ident::new_raw(name, span),
    }
}

/// The column type's name inside `table`'s module: `Name` for `name`.
pub fn column_type_name(table: &Ident, field: &Ident) -> Ident {
    Ident::new(&type_name(&field.unraw().to_string()), table.span())
}

/// The path to a column type from beside its table: `users::Name`.
pub fn column_type(table: &Ident, field: &Ident) -> TokenStream {
    let module = columns_module(table);
    let name = column_type_name(table, field);
    quote!(#module::#name)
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

/// `field`'s name as the const argument of `drizzle::core::NamedColumn`: its
/// 64-bit FNV-1a hash.
///
/// A `FromRow` derive knows a column only as `Users::name`, a value whose type
/// it cannot name (the module `users` need not be in scope there). It looks
/// the type up on `Users` through this key.
pub fn field_key(field: &Ident) -> u64 {
    fnv1a(&field.unraw().to_string())
}

/// The 64-bit FNV-1a hash of `name`.
fn fnv1a(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `bytes` as a type-level list of hex digits, by which scope entries and
/// columns compare (see `drizzle_core::scope`).
fn hex_digits(bytes: &[u8]) -> TokenStream {
    const NIBBLES: [&str; 16] = [
        "H0", "H1", "H2", "H3", "H4", "H5", "H6", "H7", "H8", "H9", "HA", "HB", "HC", "HD", "HE",
        "HF",
    ];
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .fold(quote!(drizzle::core::Nil), |tail, nibble| {
            let nibble = quote::format_ident!("{}", NIBBLES[usize::from(nibble)]);
            quote!(drizzle::core::Cons<drizzle::core::scope::name::#nibble, #tail>)
        })
}

/// The module with the types of `table`'s columns, and what a query's scope
/// needs to know about the table.
///
/// The module and the column types inside are as visible as the table (see
/// [`visibility_one_level_down`]).
///
/// `sql_identity` is the table's SQL name, schema-qualified when it has one.
pub fn generate_columns_module(
    table: &Ident,
    vis: &syn::Visibility,
    fields: &[&Ident],
    sql_identity: &str,
) -> TokenStream {
    let [.., a, b, c, d] = fnv1a(sql_identity).to_be_bytes();
    let name_key = hex_digits(&[a, b, c, d]);
    let module = columns_module(table);
    let doc = format!(" Column types of `{table}`.");
    let item_vis = visibility_one_level_down(vis);
    let items = fields.iter().map(|field| {
        let column = column_type_name(table, field);
        quote! {
            #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
            #item_vis struct #column<__Source = ()>(
                pub(super) ::core::marker::PhantomData<fn() -> __Source>,
            );

            impl<__Source> #column<__Source> {
                pub const fn new() -> Self {
                    Self(::core::marker::PhantomData)
                }
            }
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
        let column = column_type(table, field);
        quote!(#column<drizzle::core::AliasKey<__Tag>>)
    });
    let named_columns = fields.iter().map(|field| {
        let key = field_key(field);
        let column = column_type(table, field);
        quote! {
            impl drizzle::core::scope::NamedColumn<#key> for #table {
                type Column = #column;
            }
            impl<__Tag: drizzle::core::Tag> drizzle::core::scope::NamedColumn<#key> for #alias<__Tag> {
                type Column = #column<drizzle::core::AliasKey<__Tag>>;
            }
        }
    });
    let keyed_columns = fields.iter().enumerate().map(|(index, field)| {
        let column = column_type(table, field);
        let index = u16::try_from(index).unwrap_or(u16::MAX).to_be_bytes();
        let index = hex_digits(if index[0] == 0 { &index[1..] } else { &index });
        quote! {
            impl<__Source: drizzle::core::ColumnSource<#table>> drizzle::core::scope::KeyedColumn
                for #column<__Source>
            {
                type Key = drizzle::core::scope::ColumnKey<__Source::Source, #table, #index>;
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
        impl<__Tag: drizzle::core::Tag> drizzle::core::expr::ExprSources for #alias<__Tag> {
            type Sources = drizzle::core::Src<drizzle::core::AliasKey<__Tag>, Self>;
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

        impl<__Tag: drizzle::core::Tag> drizzle::core::scope::SourceColumns for #alias<__Tag> {
            type Columns = #aliased_columns;
            type Owner = Self;
        }

        #(#named_columns)*
        #(#keyed_columns)*
    }
}
