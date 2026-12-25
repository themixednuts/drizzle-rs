//! The `Select*`, `PartialSelect*`, `Insert*` and `Update*` models of a table
//! or view, shared by every dialect.
//!
//! An insert model tracks which columns were set in its type parameter: a
//! tuple with `ColumnSet<Column>` or `ColumnNotSet<Column>` per column.

use super::generators::model_std_impls;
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
    /// The type of the field's column.
    pub column: TokenStream,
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

        impl<'a> drizzle::core::SQLPartial<'a, #value<'a>> for #select {
            type Partial = #partial_select;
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

    let names: Vec<_> = fields.iter().map(|field| field.ident).collect();
    let types = fields.iter().map(|field| &field.insert_type);
    let indices: Vec<_> = (0..fields.len()).collect();
    let std_impls = state_model_std_impls(insert, &names, "_pattern");
    let nothing_set: Vec<_> = fields.iter().map(ModelField::not_set).collect();
    let required_set = fields.iter().map(|field| {
        if field.required {
            field.set()
        } else {
            field.not_set()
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
        #std_impls

        #vis struct #insert<'a, __State = (#(#nothing_set,)*)> {
            #(#names: #types,)*
            _pattern: ::core::marker::PhantomData<__State>,
        }

        impl<'a, __State> ::core::default::Default for #insert<'a, __State> {
            fn default() -> Self {
                Self {
                    #(#names: #defaults,)*
                    _pattern: ::core::marker::PhantomData,
                }
            }
        }

        impl<'a> #insert<'a, (#(#nothing_set,)*)> {
            #[allow(clippy::too_many_arguments)]
            pub fn new(#(#required_params),*) -> #insert<'a, (#(#required_set,)*)> {
                #insert {
                    #(#required_values,)*
                    ..::core::default::Default::default()
                }
            }
        }

        impl<'a, __State> #insert<'a, __State> {
            /// Copies the values this model borrows, so it can be kept.
            pub fn into_owned(self) -> #insert<'static, __State> {
                #insert {
                    #(#names: self.#names.into_owned(),)*
                    _pattern: ::core::marker::PhantomData,
                }
            }
        }

        #(#setters)*

        impl<'a, __State> drizzle::core::SQLModel<'a, #value<'a>> for #insert<'a, __State> {
            const COLUMNS: &'static [drizzle::core::ColumnRef] = <#struct_ident as drizzle::core::DrizzleTable>::TABLE_REF.columns;

            fn mark_columns(&self, set: &mut [bool]) {
                #(set[#indices] |= !::core::matches!(self.#names, #insert_value::Omit);)*
            }

            fn write_values(self, set: &[bool], sql: &mut drizzle::core::SQL<'a, #value<'a>>) {
                let mut first = true;
                #(
                    if set[#indices] {
                        if !::core::mem::take(&mut first) {
                            sql.push_mut(drizzle::core::Token::COMMA);
                        }
                        match self.#names {
                            #insert_value::Omit => sql.push_default(&<#struct_ident as drizzle::core::DrizzleTable>::TABLE_REF, #indices),
                            #insert_value::Null => sql.append_mut(drizzle::core::SQL::param(#value::Null)),
                            #insert_value::Value(wrapper) => sql.append_mut(wrapper.value),
                        }
                    }
                )*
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
    let Models { insert, fields, .. } = models;
    let method = format_ident!("with_{}", field.ident);
    let name = field.ident;
    let insert_type = &field.insert_type;
    let (generics, argument, value) = if field.from_json.is_some() || field.required {
        (
            TokenStream::new(),
            insert_argument(field),
            insert_expression(field, &format_ident!("value")),
        )
    } else {
        // A column that `new()` does not take may be left out, so its setter
        // accepts an `Option` too.
        (
            quote!(<__V: drizzle::core::InsertArg<#insert_type, __Via>, __Via>),
            quote!(__V),
            quote!(drizzle::core::InsertArg::into_insert_value(value)),
        )
    };

    // One type parameter per column; this one's state becomes `ColumnSet`.
    let states: Vec<_> = (0..fields.len())
        .map(|index| format_ident!("__State{index}"))
        .collect();
    let new_states = states.iter().enumerate().map(|(i, state)| {
        if i == index {
            field.set()
        } else {
            quote!(#state)
        }
    });
    let others = other_fields(fields, name);

    quote! {
        impl<'a, #(#states),*> #insert<'a, (#(#states,)*)> {
            pub fn #method #generics(self, value: #argument) -> #insert<'a, (#(#new_states,)*)> {
                #insert {
                    #name: #value,
                    #(#others: self.#others,)*
                    _pattern: ::core::marker::PhantomData,
                }
            }
        }
    }
}

impl ModelField<'_> {
    /// The insert model's state when the field has a value.
    fn set(&self) -> TokenStream {
        let column = &self.column;
        quote!(drizzle::core::ColumnSet<#column>)
    }

    /// The insert model's state when the field has no value yet.
    fn not_set(&self) -> TokenStream {
        let column = &self.column;
        quote!(drizzle::core::ColumnNotSet<#column>)
    }
}

/// `Debug` and `Clone` of an insert or update model in any state. A derive
/// would require the traits of the state's markers. `state` is the field that
/// holds the state.
fn state_model_std_impls(model: &Ident, names: &[&Ident], state: &str) -> TokenStream {
    let state = format_ident!("{state}");
    quote! {
        impl<__State> ::core::fmt::Debug for #model<'_, __State> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(::core::stringify!(#model))
                    #(.field(::core::stringify!(#names), &self.#names))*
                    .finish()
            }
        }

        impl<__State> ::core::clone::Clone for #model<'_, __State> {
            fn clone(&self) -> Self {
                Self {
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                    #state: ::core::marker::PhantomData,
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

    let names: Vec<_> = fields.iter().map(|field| field.ident).collect();
    let types = fields.iter().map(|field| &field.update_type);
    let std_impls = state_model_std_impls(update, &names, "_state");
    let column_names = fields.iter().map(|field| field.column_name);
    let setters = fields
        .iter()
        .filter(|field| field.writable)
        .map(|field| update_setter(models, field));

    quote! {
        #std_impls

        // `__State` is `Empty` until a field is set.
        #vis struct #update<'a, __State = drizzle::core::Empty> {
            #(pub(crate) #names: #types,)*
            pub(crate) _state: ::core::marker::PhantomData<__State>,
        }

        impl<'a> ::core::default::Default for #update<'a> {
            fn default() -> Self {
                Self {
                    #(#names: #update_value::Skip,)*
                    _state: ::core::marker::PhantomData,
                }
            }
        }

        #(#setters)*

        impl<'a> drizzle::core::ToSQL<'a, #value<'a>> for #update<'a, drizzle::core::NonEmpty> {
            fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                let mut assignments = drizzle::core::alloc::vec::Vec::new();
                #(
                    match &self.#names {
                        #update_value::Skip => {}
                        #update_value::Null => {
                            assignments.push((#column_names, drizzle::core::SQL::param(#value::Null)));
                        }
                        #update_value::Value(wrapper) => {
                            assignments.push((#column_names, wrapper.value.clone()));
                        }
                    }
                )*
                drizzle::core::SQL::assignments_sql(assignments)
            }
        }
    }
}

/// `with_{field}` of the update model, which makes it `NonEmpty`.
fn update_setter(models: &Models, field: &ModelField) -> TokenStream {
    let Models { update, fields, .. } = models;
    let method = format_ident!("with_{}", field.ident);
    let name = field.ident;
    let update_type = &field.update_type;
    let others = other_fields(fields, name);

    // A JSON payload column accepts the payload, `Json(payload)`, or an SQL
    // operand (placeholder, expression, EXCLUDED reference, or update value).
    let (generics, argument, value) = if field.from_json.is_some() {
        (
            quote!(<__V: drizzle::core::json::JsonColumnArg<#update_type, __Via>, __Via>),
            quote!(__V),
            quote!(drizzle::core::json::JsonColumnArg::into_json_column(value)),
        )
    } else {
        (
            quote!(<__V: ::core::convert::Into<#update_type>>),
            quote!(__V),
            quote!(::core::convert::Into::into(value)),
        )
    };

    quote! {
        impl<'a, __State> #update<'a, __State> {
            pub fn #method #generics(self, value: #argument) -> #update<'a, drizzle::core::NonEmpty> {
                #update {
                    #name: #value,
                    #(#others: self.#others,)*
                    _state: ::core::marker::PhantomData,
                }
            }
        }
    }
}
