//! A table's keys and constraints: their names, their checks at compile time
//! and what the query builders know about them.

#[cfg(any(feature = "postgres", feature = "mysql"))]
use drizzle_migrations::attributes::ForeignKey;
use drizzle_migrations::attributes::UniqueConstraint;
#[cfg(any(feature = "postgres", feature = "mysql"))]
use drizzle_types::names::composite_foreign_key_name_columns;
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::Path;

use super::{FieldInfo, Table, TableDialect, columns};
use crate::common::const_sql::ConstSql;

/// A `CHECK` constraint of a field or the table.
pub struct Check<'a> {
    pub name: String,
    pub is_named: bool,
    /// The column whose field declares it.
    pub column: Option<&'a str>,
    pub expr: &'a str,
}

impl<D: TableDialect> Table<D> {
    /// The name of a table-level unique constraint.
    pub fn unique_name(&self, unique: &UniqueConstraint) -> String {
        unique
            .name
            .clone()
            .unwrap_or_else(|| self.default_unique_name(&self.column_names(&unique.columns)))
    }

    /// The name of the unique constraint on `columns` when none is given.
    pub fn default_unique_name(&self, columns: &[&str]) -> String {
        format!("{}_{}{}", self.name, columns.join("_"), D::UNIQUE_SUFFIX)
    }

    /// The columns in the default name of a foreign key: the first of them, or
    /// all when another key starts with the same column and takes that name.
    #[cfg(any(feature = "postgres", feature = "mysql"))]
    pub fn foreign_key_name_columns<'a>(&'a self, key: &'a ForeignKey) -> Vec<&'a str> {
        let collides = self
            .foreign_keys
            .iter()
            .any(|other| !std::ptr::eq(other, key) && other.columns.first() == key.columns.first());
        let mut columns = self.column_names(&key.columns);
        let count = composite_foreign_key_name_columns(&columns, collides).len();
        columns.truncate(count);
        columns
    }

    /// The checks of the fields, then of the table.
    pub fn checks(&self) -> Vec<Check<'_>> {
        let on_fields = self.fields.iter().filter_map(|field| {
            Some(Check {
                name: format!("{}_{}_check", self.name, field.column_name),
                is_named: false,
                column: Some(&field.column_name),
                expr: field.attrs.check.as_deref()?.trim(),
            })
        });
        let count = self.attrs.checks.len();
        let on_table = self.attrs.checks.iter().enumerate().map(|(index, check)| {
            let number = if count == 1 {
                String::new()
            } else {
                (index + 1).to_string()
            };
            Check {
                name: check
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("{}_check{number}", self.name)),
                is_named: check.name.is_some(),
                column: None,
                expr: check.expr.trim(),
            }
        });
        on_fields.chain(on_table).collect()
    }
}

/// What a foreign key means to tables and views alike: the declaring table can
/// be joined with the one it references.
///
/// Also checks that each column has the type of the one it references.
pub fn foreign_keys<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let checks = table.foreign_keys.iter().flat_map(|key| {
        let target = &key.target;
        key.columns
            .iter()
            .zip(&key.target_columns)
            .map(move |(column, target_column)| {
                quote_spanned! {column.span()=>
                    const _: () = drizzle::core::check_foreign_key(
                        &#ident::#column,
                        &#target::#target_column,
                    );
                }
            })
    });

    let mut targets: Vec<(&Path, Vec<_>)> = Vec::new();
    for key in &table.foreign_keys {
        match targets
            .iter_mut()
            .find(|(target, _)| **target == key.target)
        {
            Some((_, keys)) => keys.push(key),
            None => targets.push((&key.target, vec![key])),
        }
    }
    // Only the declaring table implements these, so two tables with keys to
    // each other never emit the same impl; `JoinKey` derives the reverse join
    // from this side's key.
    let relations = targets.iter().map(|(target, keys)| {
        // With several keys, a join has to say which one it follows.
        let joinable = (keys.len() == 1).then(|| {
            let columns = table.column_names(&keys[0].columns);
            let target_columns = keys[0]
                .target_columns
                .iter()
                .map(|column| columns::name_const::<D>(target, column));
            quote! {
                impl drizzle::core::Joinable<#target> for #ident {
                    fn fk_columns() -> &'static [(&'static str, &'static str)] {
                        const PAIRS: &[(&str, &str)] = &[#((#columns, #target_columns)),*];
                        PAIRS
                    }
                }
            }
        });
        quote! {
            impl drizzle::core::Relation<#target> for #ident {}
            #joinable
        }
    });
    quote! {
        #(#checks)*
        #(#relations)*
    }
}

/// Tells the query builders which constraints the table has, and which of its
/// columns `ON CONFLICT` can name.
pub fn table_impls<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let dependencies = table.dependencies();
    let references = crate::common::driver_row::column_list(&dependencies);
    let fields = &table.fields;
    let has_unique = !table.attrs.unique.is_empty() || fields.iter().any(FieldInfo::is_unique);
    let kinds = [
        (quote!(PrimaryKeyK), table.primary_key().count() > 0),
        (quote!(ForeignKeyK), !table.foreign_keys.is_empty()),
        (quote!(UniqueK), has_unique),
        (quote!(CheckK), !table.checks().is_empty()),
    ];
    let kinds = kinds.iter().filter(|(_, has)| *has).map(|(kind, _)| kind);
    let conflict_targets = conflict_targets(table);
    quote! {
        impl drizzle::core::ReferencedTables for #ident {
            type Tables = #references;
        }
        #(impl drizzle::core::HasConstraint<drizzle::core::#kinds> for #ident {})*
        #conflict_targets
    }
}

/// Lets an insert name a unique set of columns in `ON CONFLICT`: a column, or
/// a tuple of them.
fn conflict_targets<D: TableDialect>(table: &Table<D>) -> TokenStream {
    if !D::HAS_CONFLICT_TARGETS {
        return TokenStream::new();
    }
    let ident = &table.ident;
    let primary_key: Vec<_> = table.primary_key().collect();
    let primary_key = (!primary_key.is_empty()).then(|| {
        let name = D::primary_key_name(table);
        (primary_key, name)
    });
    let on_fields = table
        .fields
        .iter()
        .filter(|field| field.is_unique())
        .map(|field| {
            let name = table.default_unique_name(&[&field.column_name]);
            (vec![field], Some(name))
        });
    let on_table = table.attrs.unique.iter().map(|unique| {
        let columns = table.columns(&unique.columns).collect();
        (columns, Some(table.unique_name(unique)))
    });

    let mut seen: Vec<Vec<&str>> = Vec::new();
    primary_key
        .into_iter()
        .chain(on_fields)
        .chain(on_table)
        .filter_map(|(fields, name)| {
            let names: Vec<&str> = fields
                .iter()
                .map(|field| field.column_name.as_str())
                .collect();
            if seen.contains(&names) {
                return None;
            }
            let types: Vec<_> = fields
                .iter()
                .map(|field| table.column_type(field))
                .collect();
            let target = match types.as_slice() {
                [column] => column.clone(),
                _ => quote!((#(#types,)*)),
            };
            let named = name.map(|name| {
                quote! {
                    impl drizzle::core::NamedConstraint<#ident> for #target {
                        fn constraint_name(&self) -> &'static str {
                            #name
                        }
                    }
                }
            });
            let keys = names.iter().map(|name| ConstSql::from(*name).quoted('"'));
            let keys = ConstSql::join(keys, ", ");
            let tokens = quote! {
                impl drizzle::core::ConflictTarget<#ident> for #target {
                    fn conflict_keys(&self) -> &'static str {
                        #keys
                    }
                }
                #named
            };
            seen.push(names);
            Some(tokens)
        })
        .collect()
}
