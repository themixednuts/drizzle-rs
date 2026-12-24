//! The `SQLiteFromRow`, `PostgresFromRow` and `MySQLFromRow` derives.
//!
//! Each derive gives a result struct `TryFrom<&Row>`, `FromDrizzleRow` and
//! `RowColumnList` for the dialect's row types (per enabled driver for
//! `SQLite` and `PostgreSQL`, driver-neutral for `MySQL`). Structs with named
//! fields also get a `Struct::Select` selector plus the `SelectTableFields`
//! impl the query builder uses to check, when a query runs, that every table
//! the struct reads is in scope and that outer-joined fields are `Option`.

use crate::common::column_types::field_key;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::common::driver_row::DriverRow;
#[cfg(feature = "mysql")]
use crate::common::driver_row::column_list;
use crate::common::{extract_struct_fields, parse_column_reference};
use crate::paths::core as core_paths;
use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::{DeriveInput, Expr, ExprPath, Field, Ident, Meta, Result, Visibility};

type Fields = syn::punctuated::Punctuated<Field, syn::Token![,]>;

fn parse_default_from_table(input: &DeriveInput) -> Result<Option<ExprPath>> {
    let mut found: Option<ExprPath> = None;

    for attr in &input.attrs {
        if let Some(ident) = attr.path().get_ident()
            && ident == "from"
            && let Meta::List(meta_list) = &attr.meta
        {
            let expr = syn::parse2::<Expr>(meta_list.tokens.clone())?;
            let Expr::Path(path) = expr else {
                return Err(syn::Error::new_spanned(
                    &attr.meta,
                    "expected #[from(TableType)]",
                ));
            };

            if found.is_some() {
                return Err(syn::Error::new_spanned(
                    &attr.meta,
                    "duplicate #[from(...)] attribute",
                ));
            }

            found = Some(path);
        }
    }

    Ok(found)
}

fn extract_table_from_column_ref(column_ref: &ExprPath) -> Option<syn::Path> {
    let segment_count = column_ref.path.segments.len();
    if segment_count == 0 {
        return None;
    }

    let mut table_path = syn::Path {
        leading_colon: column_ref.path.leading_colon,
        segments: syn::punctuated::Punctuated::new(),
    };

    for segment in column_ref.path.segments.iter().take(segment_count - 1) {
        table_path.segments.push(segment.clone());
    }

    if table_path.segments.is_empty() {
        None
    } else {
        Some(table_path)
    }
}

fn path_eq(a: &syn::Path, b: &syn::Path) -> bool {
    a.to_token_stream().to_string() == b.to_token_stream().to_string()
}

fn collect_required_tables(fields: &Fields, default_from: Option<&ExprPath>) -> Vec<syn::Path> {
    let mut tables: Vec<syn::Path> = Vec::new();

    if let Some(default_table) = default_from
        && !tables.iter().any(|t| path_eq(t, &default_table.path))
    {
        tables.push(default_table.path.clone());
    }

    for field in fields {
        if let Some(column_ref) = parse_column_reference(field) {
            if let Some(table_path) = extract_table_from_column_ref(&column_ref)
                && !tables.iter().any(|t| path_eq(t, &table_path))
            {
                tables.push(table_path);
            }
        } else if let Some(default_table) = default_from
            && !tables.iter().any(|t| path_eq(t, &default_table.path))
        {
            tables.push(default_table.path.clone());
        }
    }

    tables
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn should_decode_named_fields_by_name(
    fields: &Fields,
    is_tuple: bool,
    default_from: Option<&ExprPath>,
) -> bool {
    if is_tuple || default_from.is_some() {
        return false;
    }

    !fields
        .iter()
        .any(|field| parse_column_reference(field).is_some())
}

/// Builds `Cons<TableFields<Table, Cons<Field, ...>, Cons<Column, ...>>, ...>`:
/// every table the selector reads, with the field types and columns read from
/// it. Strict decode checks that each table is in scope, that outer-joined
/// ones decode to `Option`, and that the columns are grouped.
fn build_table_fields_type(fields: &Fields, default_from: Option<&ExprPath>) -> TokenStream {
    let type_set_nil = core_paths::type_set_nil();
    let type_set_cons = core_paths::type_set_cons();
    let field_table = |field: &Field| {
        parse_column_reference(field).map_or_else(
            || default_from.map(|table| table.path.clone()),
            |column_ref| extract_table_from_column_ref(&column_ref),
        )
    };

    // The table's field that `field` reads: named by `#[column(...)]`, else
    // the field of the same name.
    let field_column = |field: &Field| {
        parse_column_reference(field).map_or_else(
            || field.ident.clone(),
            |column_ref| {
                column_ref
                    .path
                    .segments
                    .last()
                    .map(|segment| segment.ident.clone())
            },
        )
    };

    collect_required_tables(fields, default_from)
        .iter()
        .rev()
        .fold(type_set_nil.clone(), |acc, table_path| {
            let (field_types, columns) = fields
                .iter()
                .rev()
                .filter(|field| field_table(field).is_some_and(|t| path_eq(&t, table_path)))
                .fold(
                    (type_set_nil.clone(), type_set_nil.clone()),
                    |(field_types, columns), field| {
                        let ty = &field.ty;
                        let field_types = quote!(#type_set_cons<#ty, #field_types>);
                        let Some(key) = field_column(field).as_ref().map(field_key) else {
                            return (field_types, columns);
                        };
                        let column = quote! {
                            <#table_path as drizzle::core::scope::NamedColumn<#key>>::Column
                        };
                        (field_types, quote!(#type_set_cons<#column, #columns>))
                    },
                );
            quote! {
                #type_set_cons<
                    drizzle::core::TableFields<#table_path, #field_types, #columns>,
                    #acc
                >
            }
        })
}

fn generate_table_fields_impl(
    struct_name: &Ident,
    fields: &Fields,
    default_from: Option<&ExprPath>,
) -> TokenStream {
    let table_fields = build_table_fields_type(fields, default_from);
    quote! {
        impl drizzle::core::SelectTableFields for #struct_name {
            type TableFields = #table_fields;
        }
    }
}

#[cfg(feature = "postgres")]
mod postgres;
#[cfg(feature = "sqlite")]
mod sqlite;

// =============================================================================
// Shared Helper Functions
// =============================================================================

/// Where a field's column is in the row.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
enum ColumnAt {
    /// At this `usize` expression.
    Index(TokenStream),
    /// Wherever the column has this name.
    Name(String),
    /// By name at the start of the row (`offset == 0`), at `nested` otherwise.
    NameAtStart { name: String, nested: TokenStream },
}

/// Implements row decoding for the struct, once for each of `drivers`: a row
/// type, and whether its columns can be read by name.
///
/// `TryFrom<&Row>`, which raw queries use, reads named fields by column name
/// where the driver can. `FromDrizzleRow`, which query builders use, does so
/// only for a struct whose fields name no columns, and only at the start of
/// the row: a name lookup returns the first column with that name, which in a
/// joined row may belong to an earlier part of the selection.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn generate_row_impls(
    struct_name: &Ident,
    fields: &Fields,
    is_tuple: bool,
    default_from: Option<&ExprPath>,
    drivers: impl IntoIterator<Item = (DriverRow, bool)>,
    field_value: impl Fn(&ColumnAt, &Field) -> TokenStream,
) -> TokenStream {
    let construct = |column_at: &dyn Fn(usize, String) -> ColumnAt| {
        let values = fields.iter().enumerate().map(|(index, field)| {
            let name = field.ident.as_ref().map(|name| name.unraw().to_string());
            field_value(&column_at(index, name.unwrap_or_default()), field)
        });
        if is_tuple {
            quote!(::std::result::Result::Ok(Self(#(#values),*)))
        } else {
            let names = fields.iter().map(|field| &field.ident);
            quote!(::std::result::Result::Ok(Self { #(#names: #values),* }))
        }
    };
    let by_index = construct(&|index, _| ColumnAt::Index(quote!(offset + #index)));
    let by_name = construct(&|_, name| ColumnAt::Name(name));
    let by_name_at_start = construct(&|index, name| ColumnAt::NameAtStart {
        name,
        nested: quote!(offset + #index),
    });
    let first_columns = quote!(drizzle::core::FromDrizzleRow::from_row_at(row, 0));
    let builder_by_name = should_decode_named_fields_by_name(fields, is_tuple, default_from);
    let columns: Vec<_> = fields.iter().map(|field| &field.ty).collect();

    let mut impls = TokenStream::new();
    for (row, has_names) in drivers {
        let (raw, builder) = match (has_names && !is_tuple, builder_by_name) {
            (false, _) => (&first_columns, &by_index),
            (true, false) => (&by_name, &by_index),
            (true, true) => (&first_columns, &by_name_at_start),
        };
        impls.extend(row.try_from_impl(struct_name, raw));
        impls.extend(row.decode_impls(struct_name, &columns, builder));
    }
    impls
}

/// Generate `ToSQL` implementation for `FromRow` structs.
///
/// This allows using the struct as a column selector in queries.
fn generate_tosql_impl(
    struct_name: &Ident,
    struct_vis: &Visibility,
    default_from: Option<&ExprPath>,
    fields: &Fields,
    is_tuple: bool,
    value_type: &TokenStream,
) -> TokenStream {
    if is_tuple {
        return quote! {};
    }

    let sql = core_paths::sql();
    let to_sql = core_paths::to_sql();
    let token = core_paths::token();
    let selector_ident = format_ident!("__DrizzleSelect{}", struct_name);
    let select_const_ident = format_ident!("Select");
    let selector_sources = collect_required_tables(fields, default_from)
        .iter()
        .rev()
        .fold(
            quote!(()),
            |tail, table| quote!((drizzle::core::Src<#table>, #tail)),
        );

    // A column that two fields read keeps the name of the first.
    let mut read = std::collections::HashSet::new();
    let output_names = fields
        .iter()
        .filter_map(|field| {
            let name = field.ident.as_ref()?;
            let (table, column) = match parse_column_reference(field) {
                Some(column) => (
                    extract_table_from_column_ref(&column)?,
                    column.path.segments.last()?.ident.clone(),
                ),
                None => (default_from?.path.clone(), name.clone()),
            };
            let key = field_key(&column);
            if !read.insert((quote!(#table).to_string(), key.to_string())) {
                return None;
            }
            let name = name.unraw().to_string();
            Some(quote! {
                impl drizzle::core::FieldOfColumn<
                    <#table as drizzle::core::scope::NamedColumn<#key>>::Column
                > for #struct_name {
                    const FIELD: &'static str = #name;
                }
            })
        })
        .collect::<Vec<_>>();

    let column_specs = fields
        .iter()
        .map(|field| {
            let field_name = field.ident.as_ref().unwrap();
            let field_name_str = field_name.unraw().to_string();

            parse_column_reference(field).map_or_else(
                || {
                    default_from.map_or_else(
                        || {
                            quote! {
                                columns.push(#sql::ident(#field_name_str));
                            }
                        },
                        |default_table| {
                            quote! {
                                columns.push(#to_sql::to_sql(&#default_table::#field_name).alias(#field_name_str));
                            }
                        },
                    )
                },
                |column_ref| {
                    quote! {
                        columns.push(#to_sql::to_sql(&#column_ref).alias(#field_name_str));
                    }
                },
            )
        })
        .collect::<Vec<_>>();

    quote! {
        #[doc(hidden)]
        #[derive(Clone, Copy, Debug, Default)]
        #struct_vis struct #selector_ident;

        impl #struct_name {
            #[doc(hidden)]
            #[allow(non_upper_case_globals)]
            #struct_vis const #select_const_ident: #selector_ident = #selector_ident;
        }

        impl<'a> #to_sql<'a, #value_type<'a>> for #struct_name {
            fn to_sql(&self) -> #sql<'a, #value_type<'a>> {
                let mut columns = ::std::vec::Vec::new();
                #(#column_specs)*
                #sql::join(columns, #token::COMMA)
            }
        }

        impl<'a> #to_sql<'a, #value_type<'a>> for #selector_ident {
            fn to_sql(&self) -> #sql<'a, #value_type<'a>> {
                let mut columns = ::std::vec::Vec::new();
                #(#column_specs)*
                #sql::join(columns, #token::COMMA)
            }
        }

        // The selector reads every table its fields come from.
        impl drizzle::core::expr::ExprSources for #selector_ident {
            type Sources = #selector_sources;
        }

        impl drizzle::core::IntoSelectTarget for #selector_ident {
            type Marker = drizzle::core::SelectAs<#struct_name>;
        }

        #(#output_names)*
    }
}

// =============================================================================
// SQLite FromRow Implementation
// =============================================================================

/// Generate SQLite-specific `FromRow` implementation
#[cfg(feature = "sqlite")]
pub fn generate_sqlite_from_row_impl(input: &DeriveInput) -> Result<TokenStream> {
    let struct_name = &input.ident;
    let default_from = parse_default_from_table(input)?;
    let (fields, is_tuple) = extract_struct_fields(input)?;
    let sqlite_value = crate::paths::sqlite::sqlite_value();
    let row_impls = generate_row_impls(
        struct_name,
        fields,
        is_tuple,
        default_from.as_ref(),
        crate::sqlite::rows::driver_rows()
            .into_iter()
            .map(|driver| (driver.row, driver.by_name)),
        sqlite::field_value,
    );

    // Generate ToSQL implementation
    let tosql_impl = generate_tosql_impl(
        struct_name,
        &input.vis,
        default_from.as_ref(),
        fields,
        is_tuple,
        &sqlite_value,
    );

    let into_select_target = core_paths::into_select_target();
    let select_as = quote!(drizzle::core::SelectAs<#struct_name>);
    let select_as_from = quote!(drizzle::core::SelectAsFrom);
    let select_as_from_impl = default_from.as_ref().map_or_else(
        || {
            quote! {
                impl<__Table> #select_as_from<__Table> for #struct_name {}
            }
        },
        |default_table| {
            quote! {
                impl #select_as_from<#default_table> for #struct_name {}
            }
        },
    );

    let required_tables_impl =
        generate_table_fields_impl(struct_name, fields, default_from.as_ref());

    Ok(quote! {
        #row_impls
        #tosql_impl
        #select_as_from_impl
        #required_tables_impl
        impl #into_select_target for #struct_name {
            type Marker = #select_as;
        }
    })
}

// =============================================================================
// PostgreSQL FromRow Implementation
// =============================================================================

/// Generate PostgreSQL-specific `FromRow` implementation (postgres-sync, tokio-postgres)
#[cfg(feature = "postgres")]
pub fn generate_postgres_from_row_impl(input: &DeriveInput) -> Result<TokenStream> {
    use crate::paths::postgres as postgres_paths;

    let struct_name = &input.ident;
    let default_from = parse_default_from_table(input)?;
    let (fields, is_tuple) = extract_struct_fields(input)?;
    let postgres_value = postgres_paths::postgres_value();
    // The drivers share one row type: `postgres::Row` re-exports
    // `tokio_postgres::Row`.
    let driver_row = cfg!(any(feature = "postgres-sync", feature = "tokio-postgres")).then(|| {
        (
            DriverRow {
                generics: quote!(),
                ty: postgres_paths::row(),
            },
            true,
        )
    });
    let row_impls = generate_row_impls(
        struct_name,
        fields,
        is_tuple,
        default_from.as_ref(),
        driver_row,
        postgres::field_value,
    );

    // Generate ToSQL implementation
    let tosql_impl = generate_tosql_impl(
        struct_name,
        &input.vis,
        default_from.as_ref(),
        fields,
        is_tuple,
        &postgres_value,
    );

    let select_as_from = quote!(drizzle::core::SelectAsFrom);
    let select_as_from_impl = default_from.as_ref().map_or_else(
        || {
            quote! {
                impl<__Table> #select_as_from<__Table> for #struct_name {}
            }
        },
        |default_table| {
            quote! {
                impl #select_as_from<#default_table> for #struct_name {}
            }
        },
    );

    let required_tables_impl =
        generate_table_fields_impl(struct_name, fields, default_from.as_ref());

    Ok(quote! {
        #row_impls
        #tosql_impl
        #select_as_from_impl
        #required_tables_impl
        impl drizzle::core::IntoSelectTarget for #struct_name {
            type Marker = drizzle::core::SelectAs<#struct_name>;
        }
    })
}

/// Generate the driver-neutral selector and checked row decoder for `MySQLFromRow`.
#[cfg(feature = "mysql")]
pub fn generate_mysql_from_row_impl(input: &DeriveInput) -> Result<TokenStream> {
    use crate::paths::mysql as mysql_paths;

    let struct_name = &input.ident;
    let default_from = parse_default_from_table(input)?;
    let (fields, is_tuple) = extract_struct_fields(input)?;
    let mysql_value = mysql_paths::mysql_value();
    let tosql_impl = generate_tosql_impl(
        struct_name,
        &input.vis,
        default_from.as_ref(),
        fields,
        is_tuple,
        &mysql_value,
    );

    let select_as_from = quote!(drizzle::core::SelectAsFrom);
    let select_as_from_impl = default_from.as_ref().map_or_else(
        || quote!(impl<__Table> #select_as_from<__Table> for #struct_name {}),
        |default_table| quote!(impl #select_as_from<#default_table> for #struct_name {}),
    );
    let table_fields_impl = generate_table_fields_impl(struct_name, fields, default_from.as_ref());
    let into_select_target = core_paths::into_select_target();
    let select_as = quote!(drizzle::core::SelectAs);
    let drizzle_error = core_paths::drizzle_error();
    let row_column_list = core_paths::row_column_list();
    let mysql_row = mysql_paths::mysql_row();
    let mysql_row_access = mysql_paths::mysql_row_access();
    let row_type = quote!(#mysql_row<'__drizzle_row, __DrizzleRow>);
    // A field may span several columns (a nested select model), so each one
    // starts where the previous field's columns end.
    let field_types = fields.iter().map(|field| &field.ty).collect::<Vec<_>>();
    let field_count = quote! {
        0 #(+ <#field_types as drizzle::core::FromDrizzleRow<#row_type>>::COLUMN_COUNT)*
    };
    let field_assignments = fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let field_type = &field.ty;
            let preceding = &field_types[..index];
            let value = quote! {
                <#field_type as drizzle::core::FromDrizzleRow<#row_type>>::from_row_at(
                    row,
                    offset #(+ <#preceding as drizzle::core::FromDrizzleRow<#row_type>>::COLUMN_COUNT)*,
                )?
            };
            if is_tuple {
                quote!(#value,)
            } else {
                let field_name = field.ident.as_ref().expect("named field");
                quote!(#field_name: #value,)
            }
        })
        .collect::<Vec<_>>();
    let construct = if is_tuple {
        quote!(Self(#(#field_assignments)*))
    } else {
        quote!(Self { #(#field_assignments)* })
    };
    let columns = column_list(&field_types);

    Ok(quote! {
        impl<'__drizzle_row, __DrizzleRow: #mysql_row_access + ?Sized>
            drizzle::core::FromDrizzleRow<#row_type> for #struct_name
        {
            const COLUMN_COUNT: usize = #field_count;

            fn from_row_at(
                row: &#row_type,
                offset: usize,
            ) -> ::std::result::Result<Self, #drizzle_error> {
                ::std::result::Result::Ok(#construct)
            }
        }

        impl<'__drizzle_row, __DrizzleRow: #mysql_row_access + ?Sized>
            ::std::convert::TryFrom<&#row_type> for #struct_name
        {
            type Error = #drizzle_error;

            fn try_from(row: &#row_type) -> ::std::result::Result<Self, Self::Error> {
                <Self as drizzle::core::FromDrizzleRow<#row_type>>::from_row(row)
            }
        }

        impl<'__drizzle_row, __DrizzleRow: #mysql_row_access + ?Sized>
            #row_column_list<#row_type> for #struct_name
        {
            type Columns = #columns;
        }

        #tosql_impl
        #select_as_from_impl
        #table_fields_impl
        impl #into_select_target for #struct_name {
            type Marker = #select_as<#struct_name>;
        }
    })
}
