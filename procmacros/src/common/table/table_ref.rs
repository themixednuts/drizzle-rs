//! The table's metadata: `DrizzleTable` with its `TABLE_REF`.

use drizzle_migrations::attributes::UniqueConstraint;
use drizzle_types::Dialect;
use proc_macro2::TokenStream;
use quote::quote;

use super::{Table, TableDialect, columns, dialect, option};

/// `name` as statements write it.
fn quoted<D: TableDialect>(name: &str) -> String {
    let quote = match dialect::<D>() {
        Dialect::MySQL => '`',
        Dialect::SQLite | Dialect::PostgreSQL => '"',
    };
    let name = name.replace(quote, &format!("{quote}{quote}"));
    format!("{quote}{name}{quote}")
}

/// Implements `DrizzleTable` for a table.
pub fn table_impl<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let primary_key = table.primary_key_names();
    let primary_key = option(
        (!primary_key.is_empty())
            .then(|| quote!(drizzle::core::PrimaryKeyRef { columns: &[#(#primary_key),*] })),
    );
    let foreign_keys = foreign_keys(table);
    let constraints = constraints(table);
    let dependencies = table.dependencies();
    metadata_impl(
        table,
        &quote! {
            primary_key: #primary_key,
            foreign_keys: &[#(#foreign_keys),*],
            constraints: &[#(#constraints),*],
            dependency_names:
                &[#(<#dependencies as drizzle::core::DrizzleTable>::QUALIFIED_NAME),*],
        },
    )
}

/// Implements `DrizzleTable` for a view, whose keys and references only
/// describe its rows.
pub fn view_impl<D: TableDialect>(view: &Table<D>) -> TokenStream {
    metadata_impl(
        view,
        &quote! {
            primary_key: ::core::option::Option::None,
            foreign_keys: &[],
            constraints: &[],
            dependency_names: &[],
        },
    )
}

fn metadata_impl<D: TableDialect>(table: &Table<D>, constraints: &TokenStream) -> TokenStream {
    let ident = &table.ident;
    let name = &table.name;
    let schema = D::schema(table);
    let qualified_name = schema
        .as_ref()
        .map_or_else(|| name.clone(), |schema| format!("{schema}.{name}"));
    let schema = option(schema);
    let quoted_name = table.other_schema().map_or_else(
        || quoted::<D>(name),
        |schema| format!("{}.{}", quoted::<D>(&schema), quoted::<D>(name)),
    );
    let quoted_columns: Vec<_> = table
        .fields
        .iter()
        .map(|field| format!("{quoted_name}.{}", quoted::<D>(&field.column_name)))
        .collect();
    let quoted_list = quoted_columns.join(", ");
    let column_names = table.fields.iter().map(|field| &field.column_name);
    let columns = table
        .fields
        .iter()
        .zip(&quoted_columns)
        .map(|(field, quoted)| {
            let column = &field.column_name;
            let sql_type = D::sql_type(field);
            let dialect = D::column_metadata(table, field);
            // The bits of `ColumnFlags`.
            let flags = u8::from(!field.is_nullable)
                | u8::from(field.is_primary()) << 1
                | u8::from(field.is_unique()) << 2
                | u8::from(D::has_default(field)) << 3;
            quote! {
                drizzle::core::ColumnRef {
                    table: #name,
                    name: #column,
                    quoted: ::core::option::Option::None,
                    sql_type: #sql_type,
                    flags: drizzle::core::ColumnFlags::from_bits(#flags),
                    dialect: drizzle::core::ColumnDialect::#dialect,
                }
                .with_quoted(#quoted)
            }
        });
    let dialect = D::table_metadata(table);
    quote! {
        impl drizzle::core::DrizzleTable for #ident {
            const NAME: &'static str = #name;
            const QUALIFIED_NAME: &'static str = #qualified_name;
            const SCHEMA: ::core::option::Option<&'static str> = #schema;
            const DEPENDENCY_NAMES: &'static [&'static str] =
                <Self as drizzle::core::DrizzleTable>::TABLE_REF.dependency_names;
            // The inner constant keeps what the fields borrow.
            const TABLE_REF: drizzle::core::TableRef = const { drizzle::core::TableRef {
                name: #name,
                column_names: &[#(#column_names),*],
                quoted: ::core::option::Option::None,
                schema: #schema,
                qualified_name: #qualified_name,
                columns: &[#(#columns),*],
                #constraints
                dialect: drizzle::core::TableDialect::#dialect,
            } }
            .with_quoted(#quoted_name, #quoted_list);
        }
    }
}

fn foreign_keys<D: TableDialect>(table: &Table<D>) -> impl Iterator<Item = TokenStream> {
    let default_schema = D::DEFAULT_SCHEMA;
    table.foreign_keys.iter().map(move |key| {
        let name = D::foreign_key_name(table, key);
        let name_explicit = key.options.name.is_some();
        let target = &key.target;
        let source_columns = table.column_names(&key.columns);
        let target_columns = key
            .target_columns
            .iter()
            .map(|column| columns::name_const::<D>(target, column));
        let on_delete = option(key.options.on_delete);
        let on_update = option(key.options.on_update);
        let deferrable = key.options.is_deferrable();
        let initially_deferred = key.options.initially_deferred;
        quote! {
            drizzle::core::ForeignKeyRef {
                name: #name,
                name_explicit: #name_explicit,
                target_table: <#target as drizzle::core::DrizzleTable>::NAME,
                target_schema: match <#target as drizzle::core::DrizzleTable>::SCHEMA {
                    ::core::option::Option::Some(schema) => schema,
                    ::core::option::Option::None => #default_schema,
                },
                source_columns: &[#(#source_columns),*],
                target_columns: &[#(#target_columns),*],
                on_delete: #on_delete,
                on_update: #on_update,
                deferrable: #deferrable,
                initially_deferred: #initially_deferred,
            }
        }
    })
}

/// The table's named primary key, `UNIQUE` and `CHECK` constraints. The unique
/// constraint of a field is a flag of its column.
fn constraints<D: TableDialect>(table: &Table<D>) -> Vec<TokenStream> {
    let constraint = |name: &str,
                      explicit: bool,
                      kind: TokenStream,
                      columns: &[&str],
                      check: Option<&str>,
                      unique: Option<&UniqueConstraint>| {
        let check = option(check);
        let nulls_not_distinct = unique.is_some_and(|unique| unique.nulls_not_distinct);
        let deferrable = unique.is_some_and(UniqueConstraint::is_deferrable);
        let initially_deferred = unique.is_some_and(|unique| unique.initially_deferred);
        quote! {
            drizzle::core::ConstraintRef {
                name: ::core::option::Option::Some(#name),
                name_explicit: #explicit,
                kind: drizzle::core::SQLConstraintKind::#kind,
                columns: &[#(#columns),*],
                check_expression: #check,
                nulls_not_distinct: #nulls_not_distinct,
                deferrable: #deferrable,
                initially_deferred: #initially_deferred,
            }
        }
    };
    let primary_key = table.attrs.primary_key_name.iter().map(|name| {
        let columns = table.primary_key_names();
        constraint(name, true, quote!(PrimaryKey), &columns, None, None)
    });
    let uniques = table.attrs.unique.iter().map(|unique| {
        constraint(
            &table.unique_name(unique),
            unique.name.is_some(),
            quote!(Unique),
            &table.column_names(&unique.columns),
            None,
            Some(unique),
        )
    });
    let checks = table.checks().into_iter().map(|check| {
        constraint(
            &check.name,
            check.is_named,
            quote!(Check),
            &check.column.into_iter().collect::<Vec<_>>(),
            Some(check.expr),
            None,
        )
    });
    primary_key.chain(uniques).chain(checks).collect()
}
