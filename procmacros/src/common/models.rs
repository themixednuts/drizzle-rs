//! The `Select*`, `PartialSelect*`, `Insert*` and `Update*` models of a table
//! or view, shared by every dialect.
//!
//! An insert model tracks which columns were set in its type parameter: a
//! tuple with a `{Column}Set` or `{Column}NotSet` marker per column. The
//! markers live in the table's column module (see [`super::column_types`]),
//! because `new()` and the setters name them in their signatures.

use super::column_types::{insert_state_param, not_set_marker, set_marker};
use super::generators::model_std_impls;
use crate::paths::{core as core_paths, std as std_paths};
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::Visibility;

/// What the models of one table are generated from.
pub struct Models<'a> {
    pub struct_ident: &'a Ident,
    pub vis: &'a Visibility,
    pub select: &'a Ident,
    pub partial_select: &'a Ident,
    pub insert: &'a Ident,
    pub update: &'a Ident,
    /// The dialect's bound value type, `SQLiteValue` for example.
    pub value: TokenStream,
    /// The enums a model field holds until it is written: `Omit`, `Null` or
    /// `Value` in an insert, `Skip`, `Null` or `Value` in an update.
    pub insert_value: TokenStream,
    pub update_value: TokenStream,
    pub fields: Vec<ModelField<'a>>,
}

pub struct ModelField<'a> {
    pub ident: &'a Ident,
    pub column_name: &'a str,
    /// The declared type without its `Option`.
    pub base_type: &'a syn::Type,
    /// Types of the field in each model; in the partial one it is an
    /// `Option` of `base_type`.
    pub select_type: TokenStream,
    pub insert_type: TokenStream,
    pub update_type: TokenStream,
    /// For a JSON payload, the function that makes the insert value from
    /// `Json(payload)`. Its setters take the payload itself.
    pub from_json: Option<TokenStream>,
    /// Whether the declared type is an `Option`.
    pub nullable: bool,
    /// Supplies the value of a field left out of an insert, of the declared
    /// type.
    pub default_fn: Option<TokenStream>,
    /// Whether `Insert*::new` takes the field.
    pub required: bool,
    /// Whether a statement may write the column. The database rejects a value
    /// for a generated one.
    pub writable: bool,
}

/// Generates the four models of a table and their impls.
pub fn generate(models: &Models) -> TokenStream {
    let select = select_models(models);
    let insert = insert_model(models);
    let update = update_model(models);
    quote! {
        #select
        #insert
        #update
    }
}

// =============================================================================
// Select
// =============================================================================

fn select_models(models: &Models) -> TokenStream {
    let Models {
        vis,
        select,
        partial_select,
        value,
        fields,
        ..
    } = models;
    let sql_partial = core_paths::sql_partial();

    let names: Vec<_> = fields.iter().map(|field| field.ident).collect();
    let types: Vec<_> = fields.iter().map(|field| &field.select_type).collect();
    let partial_types: Vec<_> = fields
        .iter()
        .map(|field| {
            let base_type = field.base_type;
            quote!(::core::option::Option<#base_type>)
        })
        .collect();
    let indices = (0..fields.len()).map(syn::Index::from);

    // Debug/Clone/PartialEq/Default exist when every field type has them;
    // nothing is required of user types (JSON payloads, custom columns).
    let std_impls = |model, types: &[&TokenStream]| {
        let fields: Vec<_> = names
            .iter()
            .copied()
            .zip(types.iter().map(|ty| (*ty).clone()))
            .collect();
        model_std_impls(model, &fields)
    };
    let select_std_impls = std_impls(select, &types);
    let partial_std_impls = std_impls(partial_select, &partial_types.iter().collect::<Vec<_>>());
    let sql = core_paths::sql();
    let to_sql = core_paths::to_sql();
    let read_impls = [select, partial_select].map(|model| {
        let sql_model = valueless_model_impl(models, &quote!(#model));
        quote! {
            #sql_model

            impl<'a> #to_sql<'a, #value<'a>> for #model {
                fn to_sql(&self) -> #sql<'a, #value<'a>> {
                    #sql::empty()
                }
            }
        }
    });

    quote! {
        #vis struct #select {
            #(pub #names: #types,)*
        }
        #select_std_impls

        impl ::core::convert::From<(#(#types,)*)> for #select {
            fn from(tuple: (#(#types,)*)) -> Self {
                Self {
                    #(#names: tuple.#indices,)*
                }
            }
        }

        #vis struct #partial_select {
            #(pub #names: #partial_types,)*
        }
        #partial_std_impls

        #(#read_impls)*

        impl<'a> #sql_partial<'a, #value<'a>> for #select {
            type Partial = #partial_select;
        }
    }
}

/// Implements `SQLModel` for a model that has every column of the table and no
/// insertable values.
fn valueless_model_impl(models: &Models, model: &TokenStream) -> TokenStream {
    let Models {
        struct_ident,
        value,
        ..
    } = models;
    let cow = std_paths::cow();
    let sql = core_paths::sql();
    let sql_model = core_paths::sql_model();
    let drizzle_table = core_paths::drizzle_table();
    let column_ref = core_paths::column_ref();
    quote! {
        impl<'a> #sql_model<'a, #value<'a>> for #model {
            fn columns(&self) -> #cow<'static, [#column_ref]> {
                #cow::Borrowed(<#struct_ident as #drizzle_table>::TABLE_REF.columns)
            }

            fn values(&self) -> #sql<'a, #value<'a>> {
                #sql::empty()
            }
        }
    }
}

// =============================================================================
// Insert
// =============================================================================

fn insert_model(models: &Models) -> TokenStream {
    let Models {
        struct_ident,
        vis,
        insert,
        value,
        insert_value,
        fields,
        ..
    } = models;
    let cow = std_paths::cow();
    let phantom_data = std_paths::phantom_data();
    let sql = core_paths::sql();
    let sql_model = core_paths::sql_model();
    let to_sql = core_paths::to_sql();
    let token = core_paths::token();
    let drizzle_table = core_paths::drizzle_table();
    let column_ref = core_paths::column_ref();

    let names: Vec<_> = fields.iter().map(|field| field.ident).collect();
    let types = fields.iter().map(|field| &field.insert_type);
    let indices = 0..fields.len();
    let nothing_set: Vec<_> = names
        .iter()
        .map(|name| not_set_marker(struct_ident, name))
        .collect();
    let required_set = fields.iter().map(|field| {
        if field.required {
            set_marker(struct_ident, field.ident)
        } else {
            not_set_marker(struct_ident, field.ident)
        }
    });
    let defaults = fields
        .iter()
        .map(|field| default_value(field, insert_value));
    let required: Vec<_> = fields.iter().filter(|field| field.required).collect();
    let required_params = required.iter().map(|field| {
        let name = field.ident;
        let argument = insert_argument(field);
        quote!(#name: #argument)
    });
    let required_values = required.iter().map(|field| {
        let name = field.ident;
        let value = insert_expression(field, name);
        quote!(#name: #value)
    });
    let setters = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| field.writable)
        .map(|(index, field)| insert_setter(models, index, field));

    quote! {
        #[derive(Debug, Clone)]
        #vis struct #insert<'a, T = (#(#nothing_set),*)> {
            #(#names: #types,)*
            _pattern: #phantom_data<T>,
        }

        impl<'a, T> ::core::default::Default for #insert<'a, T> {
            fn default() -> Self {
                Self {
                    #(#names: #defaults,)*
                    _pattern: #phantom_data,
                }
            }
        }

        impl<'a> #insert<'a, (#(#nothing_set),*)> {
            #[allow(clippy::too_many_arguments)]
            pub fn new(#(#required_params),*) -> #insert<'a, (#(#required_set),*)> {
                #insert {
                    #(#required_values,)*
                    ..::core::default::Default::default()
                }
            }
        }

        impl<'a, T> #insert<'a, T> {
            /// Copies the values this model borrows, so it can be kept.
            pub fn into_owned(self) -> #insert<'static, T> {
                #insert {
                    #(#names: self.#names.into_owned(),)*
                    _pattern: #phantom_data,
                }
            }
        }

        #(#setters)*

        impl<'a, T> #to_sql<'a, #value<'a>> for #insert<'a, T> {
            fn to_sql(&self) -> #sql<'a, #value<'a>> {
                #sql_model::values(self)
            }
        }

        impl<'a, T> #sql_model<'a, #value<'a>> for #insert<'a, T> {
            fn columns(&self) -> #cow<'static, [#column_ref]> {
                let all_columns = <#struct_ident as #drizzle_table>::TABLE_REF.columns;
                let mut columns = ::std::vec::Vec::new();
                #(
                    match &self.#names {
                        #insert_value::Omit => {}
                        _ => columns.push(all_columns[#indices]),
                    }
                )*
                #cow::Owned(columns)
            }

            fn values(&self) -> #sql<'a, #value<'a>> {
                let mut values = ::std::vec::Vec::new();
                #(
                    match &self.#names {
                        #insert_value::Omit => {}
                        #insert_value::Null => values.push(#sql::param(#value::Null)),
                        #insert_value::Value(wrapper) => values.push(wrapper.value.clone()),
                    }
                )*
                #sql::join(values, #token::COMMA)
            }
        }
    }
}

/// The insert value of a field that was not set.
fn default_value(field: &ModelField, insert_value: &TokenStream) -> TokenStream {
    // DEFAULT is a database clause, so the field stays omitted for it.
    let Some(default_fn) = field.default_fn.as_ref().filter(|_| field.writable) else {
        return quote!(#insert_value::Omit);
    };
    match &field.from_json {
        Some(from_json) if field.nullable => quote! {
            match (#default_fn)() {
                ::core::option::Option::Some(value) => #from_json(drizzle::core::Json(value)),
                ::core::option::Option::None => #insert_value::Null,
            }
        },
        Some(from_json) => quote!(#from_json(drizzle::core::Json((#default_fn)()))),
        None => quote!(::core::convert::Into::into((#default_fn)())),
    }
}

/// The type a constructor or setter takes for `field`.
fn insert_argument(field: &ModelField) -> TokenStream {
    if field.from_json.is_some() {
        field.base_type.to_token_stream()
    } else {
        let insert_type = &field.insert_type;
        quote!(impl ::core::convert::Into<#insert_type>)
    }
}

/// `argument`, of the type [`insert_argument`] gives, as the field's value.
fn insert_expression(field: &ModelField, argument: &Ident) -> TokenStream {
    match &field.from_json {
        Some(from_json) => quote!(#from_json(drizzle::core::Json(#argument))),
        None => quote!(::core::convert::Into::into(#argument)),
    }
}

/// `with_{field}` of the insert model, which marks the column as set.
fn insert_setter(models: &Models, index: usize, field: &ModelField) -> TokenStream {
    let Models {
        struct_ident,
        insert,
        fields,
        ..
    } = models;
    let phantom_data = std_paths::phantom_data();
    let method = format_ident!("with_{}", field.ident);
    let name = field.ident;
    let (generics, argument) = if field.from_json.is_some() {
        (TokenStream::new(), insert_argument(field))
    } else {
        let insert_type = &field.insert_type;
        (quote!(<V: ::core::convert::Into<#insert_type>>), quote!(V))
    };
    let value = insert_expression(field, &format_ident!("value"));

    // One type parameter per column; this one's state becomes `Set`.
    let states: Vec<_> = fields
        .iter()
        .map(|field| insert_state_param(struct_ident, field.ident))
        .collect();
    let new_states = states.iter().enumerate().map(|(i, state)| {
        if i == index {
            set_marker(struct_ident, name)
        } else {
            quote!(#state)
        }
    });
    let others = other_fields(fields, name);

    quote! {
        impl<'a, #(#states),*> #insert<'a, (#(#states),*)> {
            pub fn #method #generics(self, value: #argument) -> #insert<'a, (#(#new_states),*)> {
                #insert {
                    #name: #value,
                    #(#others: self.#others,)*
                    _pattern: #phantom_data,
                }
            }
        }
    }
}

fn other_fields<'a>(fields: &'a [ModelField], name: &Ident) -> Vec<&'a Ident> {
    fields
        .iter()
        .map(|field| field.ident)
        .filter(|field| *field != name)
        .collect()
}

// =============================================================================
// Update
// =============================================================================

fn update_model(models: &Models) -> TokenStream {
    let Models {
        vis,
        update,
        value,
        update_value,
        fields,
        ..
    } = models;
    let phantom_data = std_paths::phantom_data();
    let empty = core_paths::empty_marker();
    let non_empty = core_paths::non_empty_marker();
    let sql = core_paths::sql();
    let to_sql = core_paths::to_sql();

    let names: Vec<_> = fields.iter().map(|field| field.ident).collect();
    let types = fields.iter().map(|field| &field.update_type);
    let column_names = fields.iter().map(|field| field.column_name);
    let setters = fields
        .iter()
        .filter(|field| field.writable)
        .map(|field| update_setter(models, field));
    let sql_model = valueless_model_impl(models, &quote!(#update<'a, #non_empty>));

    quote! {
        // `S` is `Empty` until a field is set.
        #[derive(Debug, Clone)]
        #vis struct #update<'a, S = #empty> {
            #(pub(crate) #names: #types,)*
            pub(crate) _state: #phantom_data<S>,
        }

        impl<'a> ::core::default::Default for #update<'a> {
            fn default() -> Self {
                Self {
                    #(#names: #update_value::Skip,)*
                    _state: #phantom_data,
                }
            }
        }

        #(#setters)*

        impl<'a> #to_sql<'a, #value<'a>> for #update<'a, #non_empty> {
            fn to_sql(&self) -> #sql<'a, #value<'a>> {
                let mut assignments = ::std::vec::Vec::new();
                #(
                    match &self.#names {
                        #update_value::Skip => {}
                        #update_value::Null => {
                            assignments.push((#column_names, #sql::param(#value::Null)));
                        }
                        #update_value::Value(wrapper) => {
                            assignments.push((#column_names, wrapper.value.clone()));
                        }
                    }
                )*
                #sql::assignments_sql(assignments)
            }
        }

        // The assignments come from `ToSQL`.
        #sql_model
    }
}

/// `with_{field}` of the update model, which makes it `NonEmpty`.
fn update_setter(models: &Models, field: &ModelField) -> TokenStream {
    let Models { update, fields, .. } = models;
    let phantom_data = std_paths::phantom_data();
    let non_empty = core_paths::non_empty_marker();
    let method = format_ident!("with_{}", field.ident);
    let name = field.ident;
    let update_type = &field.update_type;
    let others = other_fields(fields, name);

    // A JSON payload column accepts the payload, `Json(payload)`, or an SQL
    // operand (placeholder, expression, EXCLUDED reference, or update value).
    let (generics, argument, value) = if field.from_json.is_some() {
        (
            quote!(<V: drizzle::core::json::JsonColumnArg<#update_type, M>, M>),
            quote!(V),
            quote!(drizzle::core::json::JsonColumnArg::into_json_column(value)),
        )
    } else {
        (
            quote!(<V: ::core::convert::Into<#update_type>>),
            quote!(V),
            quote!(::core::convert::Into::into(value)),
        )
    };

    quote! {
        impl<'a, S> #update<'a, S> {
            pub fn #method #generics(self, value: #argument) -> #update<'a, #non_empty> {
                #update {
                    #name: #value,
                    #(#others: self.#others,)*
                    _state: #phantom_data,
                }
            }
        }
    }
}
