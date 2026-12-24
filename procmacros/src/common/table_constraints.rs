//! Table-level `UNIQUE` and `CHECK` constraints, shared by the dialects.

use super::column_types::column_type;
use super::constraints::ConstraintFieldInfo;
use super::ref_gen::ConstraintRefInput;
use crate::paths::core as core_paths;
use heck::ToUpperCamelCase;
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use syn::Visibility;

/// A table-level `unique(...)`.
pub struct UniqueKey<'a> {
    pub columns: &'a [Ident],
    pub name: Option<&'a String>,
    pub deferrable: bool,
    pub initially_deferred: bool,
}

/// A table-level `check(...)`.
pub struct Check<'a> {
    pub name: Option<&'a String>,
    pub expr: &'a String,
}

/// The parts of a dialect's `MacroContext` its constraints are made from.
pub trait TableConstraints {
    type Field: ConstraintFieldInfo;

    /// Ends the name of a unique constraint that was not named explicitly.
    const UNIQUE_SUFFIX: &'static str;

    fn struct_ident(&self) -> &Ident;
    fn struct_vis(&self) -> &Visibility;
    fn table_name(&self) -> &str;
    fn fields(&self) -> &[Self::Field];
    /// The field's own `check(...)` expression.
    fn field_check(field: &Self::Field) -> Option<&String>;
    fn unique_keys(&self) -> impl Iterator<Item = UniqueKey<'_>>;
    fn checks(&self) -> impl ExactSizeIterator<Item = Check<'_>>;

    /// The names in the database of the columns the given fields declare.
    fn column_names(&self, columns: &[Ident]) -> Vec<String> {
        columns
            .iter()
            .map(|column| {
                self.fields()
                    .iter()
                    .find(|field| field.ident() == column)
                    .map_or_else(
                        || column.to_string(),
                        |field| field.column_name().to_string(),
                    )
            })
            .collect()
    }

    /// The name of a unique constraint on `columns`, given as database names.
    fn unique_name(&self, columns: &[String], explicit: Option<&String>) -> String {
        explicit.cloned().unwrap_or_else(|| {
            format!(
                "{}_{}{}",
                self.table_name(),
                columns.join("_"),
                Self::UNIQUE_SUFFIX
            )
        })
    }

    /// The name of a field's own `CHECK`.
    fn column_check_name(&self, field: &Self::Field) -> String {
        format!("{}_{}_check", self.table_name(), field.column_name())
    }

    /// The name of the `index`-th table-level `CHECK`.
    fn table_check_name(&self, index: usize, explicit: Option<&String>) -> String {
        explicit.cloned().unwrap_or_else(|| {
            if self.checks().len() == 1 {
                format!("{}_check", self.table_name())
            } else {
                format!("{}_check{}", self.table_name(), index + 1)
            }
        })
    }
}

/// Describes the constraints for the table's `TABLE_REF`.
pub fn constraint_refs<T: TableConstraints>(table: &T) -> Vec<ConstraintRefInput> {
    let on_fields = table.fields().iter().filter_map(|field| {
        let expression = T::field_check(field)?;
        Some(ConstraintRefInput {
            name: Some(table.column_check_name(field)),
            name_explicit: false,
            kind: quote! { drizzle::core::SQLConstraintKind::Check },
            columns: vec![field.column_name().to_string()],
            check_expression: Some(expression.clone()),
            deferrable: false,
            initially_deferred: false,
        })
    });
    let unique_keys = table.unique_keys().map(|unique| {
        let columns = table.column_names(unique.columns);
        ConstraintRefInput {
            name: Some(table.unique_name(&columns, unique.name)),
            name_explicit: unique.name.is_some(),
            kind: quote! { drizzle::core::SQLConstraintKind::Unique },
            columns,
            check_expression: None,
            deferrable: unique.deferrable,
            initially_deferred: unique.initially_deferred,
        }
    });
    let checks = table
        .checks()
        .enumerate()
        .map(|(index, check)| ConstraintRefInput {
            name: Some(table.table_check_name(index, check.name)),
            name_explicit: check.name.is_some(),
            kind: quote! { drizzle::core::SQLConstraintKind::Check },
            columns: Vec::new(),
            check_expression: Some(check.expr.clone()),
            deferrable: false,
            initially_deferred: false,
        });
    on_fields.chain(unique_keys).chain(checks).collect()
}

fn unique_marker(table: &Ident, index: usize) -> Ident {
    format_ident!("__UniqueComposite_{}_{}", table, index)
}

/// The column types of `columns` as a tuple.
fn column_tuple(table: &Ident, columns: &[Ident]) -> TokenStream {
    let columns = columns.iter().map(|column| column_type(table, column));
    quote!((#(#columns,)*))
}

/// Compile-time proof that `columns` is a non-empty set of `table`'s columns
/// without repeats.
fn assert_column_set(table: &Ident, columns: &TokenStream) -> TokenStream {
    let columns_belong_to = core_paths::columns_belong_to();
    let non_empty_col_set = core_paths::non_empty_col_set();
    let no_duplicate_col_set = core_paths::no_duplicate_col_set();
    quote! {
        const _: () = {
            struct __Validate;
            impl #no_duplicate_col_set<#columns> for __Validate {}

            const fn assert_columns()
            where
                (): #non_empty_col_set<#columns> + #columns_belong_to<#table, #columns>,
                __Validate: #no_duplicate_col_set<#columns>,
            {
            }
            assert_columns();
        };
    }
}

/// Generates a marker type per table-level `unique(...)`, and their names.
pub fn unique_constraint_markers(table: &impl TableConstraints) -> (TokenStream, Vec<Ident>) {
    let struct_ident = table.struct_ident();
    let struct_vis = table.struct_vis();
    let sql_constraint = core_paths::sql_constraint();
    let unique_kind = core_paths::unique_kind();

    table
        .unique_keys()
        .enumerate()
        .map(|(index, UniqueKey { columns, .. })| {
            let marker = unique_marker(struct_ident, index);
            let column_types = column_tuple(struct_ident, columns);
            let assert_columns = assert_column_set(struct_ident, &column_types);
            let tokens = quote! {
                #[doc(hidden)]
                #[allow(non_camel_case_types)]
                #[derive(Clone, Copy)]
                #struct_vis struct #marker;

                #assert_columns
                // Reports an unknown column where it is written.
                #(const _: () = { let _ = &#struct_ident::#columns; };)*

                impl #sql_constraint for #marker {
                    type Table = #struct_ident;
                    type Kind = #unique_kind;
                    type Columns = #column_types;
                }
            };
            (tokens, marker)
        })
        .unzip()
}

/// Generates a marker type per `check(...)`, on a field or the table, and
/// their names.
pub fn check_constraint_markers<T: TableConstraints>(table: &T) -> (TokenStream, Vec<Ident>) {
    let struct_ident = table.struct_ident();
    let struct_vis = table.struct_vis();
    let sql_constraint = core_paths::sql_constraint();
    let check_kind = core_paths::check_kind();

    let on_fields = table
        .fields()
        .iter()
        .filter(|field| T::field_check(field).is_some())
        .map(|field| {
            let name = field.ident().to_string().to_upper_camel_case();
            let marker = format_ident!("__Check_{}_{}", struct_ident, name);
            let column = column_type(struct_ident, field.ident());
            let columns = quote!((#column,));
            let assert_columns = assert_column_set(struct_ident, &columns);
            (marker, columns, assert_columns)
        });
    let on_table = (0..table.checks().len()).map(|index| {
        let marker = format_ident!("__CheckComposite_{}_{}", struct_ident, index);
        (marker, quote!(()), TokenStream::new())
    });

    on_fields
        .chain(on_table)
        .map(|(marker, columns, assert_columns)| {
            let tokens = quote! {
                #[doc(hidden)]
                #[allow(non_camel_case_types)]
                #struct_vis struct #marker;

                #assert_columns

                impl #sql_constraint for #marker {
                    type Table = #struct_ident;
                    type Kind = #check_kind;
                    type Columns = #columns;
                }
            };
            (tokens, marker)
        })
        .unzip()
}

/// Makes the table-level unique constraints targets of `ON CONFLICT`, by their
/// marker and by a tuple of their columns.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn unique_conflict_targets(table: &impl TableConstraints) -> TokenStream {
    let struct_ident = table.struct_ident();
    let has_constraint = core_paths::has_constraint();
    let unique_kind = core_paths::unique_kind();
    let conflict_target = core_paths::conflict_target();
    let named_constraint = core_paths::named_constraint();

    let targets: Vec<_> = table
        .unique_keys()
        .enumerate()
        .map(|(index, UniqueKey { columns, name, .. })| {
            let marker = unique_marker(struct_ident, index);
            let column_types = column_tuple(struct_ident, columns);
            let column_names = table.column_names(columns);
            let name = table.unique_name(&column_names, name);
            let conflict_columns = quote! {
                fn conflict_columns(&self) -> &'static [&'static str] { &[#(#column_names),*] }
            };
            quote! {
                impl #conflict_target<#struct_ident> for #marker { #conflict_columns }
                impl #conflict_target<#struct_ident> for #column_types { #conflict_columns }
                impl #named_constraint<#struct_ident> for #marker {
                    fn constraint_name(&self) -> &'static str { #name }
                }
            }
        })
        .collect();

    // A unique field already implements it for the table.
    let unique_on_field = table
        .fields()
        .iter()
        .any(|field| field.is_unique() && !field.is_primary());
    let has_unique = (!targets.is_empty() && !unique_on_field).then(|| {
        quote! {
            impl #has_constraint<#unique_kind> for #struct_ident {}
        }
    });
    quote! {
        #has_unique
        #(#targets)*
    }
}
