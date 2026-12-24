use crate::common::index::{self, Index};
use crate::paths::{core as core_paths, ddl::postgres as ddl_paths, postgres as postgres_paths};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Error, Expr, Ident, Meta, Result, Token, parse::Parse};

/// Attributes for the `PostgresIndex` attribute macro
/// Syntax: #[`PostgresIndex`], #[PostgresIndex(name = "users_email_idx")], or
/// #[PostgresIndex(unique, method = "btree")].
#[derive(Default)]
pub struct IndexAttributes {
    pub name: Option<String>,
    pub unique: bool,
    pub concurrent: bool,
    /// Explicit `method = "..."` (btree, hash, gin, gist, spgist, brin).
    /// `None` = not written in source. PostgreSQL's implicit default is
    /// btree and the DDL renderer treats `None` as btree, so the default is
    /// never materialized into `Some("btree")` — only an explicit
    /// `method = "..."` produces `Some`.
    pub method: Option<String>,
    pub tablespace: Option<String>,
    pub where_clause: Option<String>,
}

fn create_index_prefix(unique: bool, concurrent: bool, index_name: &str) -> String {
    let unique_kw = if unique { "UNIQUE " } else { "" };
    let concurrent_kw = if concurrent { "CONCURRENTLY " } else { "" };
    let index_name = index_name.replace('"', "\"\"");
    format!("CREATE {unique_kw}INDEX {concurrent_kw}\"{index_name}\" ON \"")
}

impl Parse for IndexAttributes {
    fn parse(input: syn::parse::ParseStream) -> Result<Self> {
        let mut attrs = Self::default();

        if input.is_empty() {
            return Ok(attrs);
        }

        // `where = "..."` needs manual handling: `where` is a Rust keyword,
        // so `Meta::parse` rejects it as a path. Everything else goes
        // through `Meta` as before.
        let mut first = true;
        while !input.is_empty() {
            if !first {
                input.parse::<Token![,]>()?;
                if input.is_empty() {
                    break;
                }
            }
            first = false;

            if input.peek(Token![where]) {
                input.parse::<Token![where]>()?;
                input.parse::<Token![=]>()?;
                let lit: syn::LitStr = input.parse()?;
                let value = lit.value();
                if value.trim().is_empty() {
                    return Err(Error::new_spanned(
                        lit,
                        "PostgreSQL partial-index predicate cannot be empty",
                    ));
                }
                if attrs.where_clause.is_some() {
                    return Err(Error::new_spanned(
                        lit,
                        "PostgreSQL index accepts only one partial-index predicate",
                    ));
                }
                attrs.where_clause = Some(value);
                continue;
            }

            let meta: Meta = input.parse()?;
            match meta {
                Meta::NameValue(name_value)
                    if name_value
                        .path
                        .get_ident()
                        .is_some_and(|ident| ident.to_string().eq_ignore_ascii_case("name")) =>
                {
                    let Expr::Lit(literal) = &name_value.value else {
                        return Err(Error::new_spanned(
                            &name_value.value,
                            "PostgreSQL index `name` expects a string literal",
                        ));
                    };
                    let syn::Lit::Str(name) = &literal.lit else {
                        return Err(Error::new_spanned(
                            &literal.lit,
                            "PostgreSQL index `name` expects a string literal",
                        ));
                    };
                    if attrs.name.is_some() {
                        return Err(Error::new_spanned(
                            name_value,
                            "PostgresIndex accepts `name` only once",
                        ));
                    }
                    let value = name.value();
                    if value.trim().is_empty() {
                        return Err(Error::new_spanned(
                            name,
                            "PostgreSQL index `name` cannot be empty",
                        ));
                    }
                    attrs.name = Some(value);
                }
                Meta::Path(path) if path.is_ident("unique") => {
                    attrs.unique = true;
                }
                Meta::Path(path) if path.is_ident("concurrent") => {
                    attrs.concurrent = true;
                }
                Meta::NameValue(nv) if nv.path.is_ident("method") => {
                    if let syn::Expr::Lit(ref lit) = nv.value
                        && let syn::Lit::Str(str_lit) = &lit.lit
                    {
                        let method = str_lit.value();
                        // Validate PostgreSQL index methods
                        match method.as_str() {
                            "btree" | "hash" | "gin" | "gist" | "spgist" | "brin" => {
                                attrs.method = Some(method);
                            }
                            _ => {
                                return Err(Error::new_spanned(
                                    str_lit,
                                    "Invalid index method. Supported methods: btree, hash, gin, gist, spgist, brin",
                                ));
                            }
                        }
                    } else {
                        return Err(Error::new_spanned(
                            &nv,
                            "Expected string literal for method",
                        ));
                    }
                }
                Meta::NameValue(nv) if nv.path.is_ident("tablespace") => {
                    if let syn::Expr::Lit(ref lit) = nv.value
                        && let syn::Lit::Str(str_lit) = &lit.lit
                    {
                        attrs.tablespace = Some(str_lit.value());
                    } else {
                        return Err(Error::new_spanned(
                            &nv,
                            "Expected string literal for tablespace",
                        ));
                    }
                }
                _ => {
                    return Err(Error::new_spanned(
                        meta,
                        "Unrecognized index attribute.\n\
                         Supported attributes:\n\
                         - name: Explicit physical index name\n\
                         - unique: Create unique index\n\
                         - concurrent: Create index concurrently\n\
                         - method: Index method (btree, hash, gin, gist, spgist, brin)\n\
                         - tablespace: Specify tablespace\n\
                         - where: Partial index condition\n\
                         See: https://www.postgresql.org/docs/current/sql-createindex.html",
                    ));
                }
            }
        }

        Ok(attrs)
    }
}

/// Generates the `PostgresIndex` implementation
pub fn postgres_index_attr_macro(
    attr: &IndexAttributes,
    input: &DeriveInput,
) -> Result<TokenStream> {
    let struct_ident = &input.ident;
    let (table_type, columns) = index::index_columns(input, "PostgresIndex")?;

    let sql_schema = core_paths::sql_schema();
    let value = postgres_paths::postgres_value();
    let schema_type = postgres_paths::postgres_schema_type();
    let index_def = ddl_paths::index_def();
    let index_column_def = ddl_paths::index_column_def();
    let postgres_item_ddl = ddl_paths::postgres_item_ddl();
    let const_format = crate::common::paths::const_format();

    let index_name = attr
        .name
        .clone()
        .unwrap_or_else(|| derived_index_name(struct_ident));
    let column_names: Vec<_> = columns
        .iter()
        .map(|(_, column)| index::column_name(column, &value))
        .collect();

    let unique_modifier = attr.unique.then(|| quote!(.unique()));
    let concurrent_modifier = attr.concurrent.then(|| quote!(.concurrently()));
    let method_modifier = attr.method.as_ref().map(|method| quote!(.method(#method)));
    let where_modifier = attr
        .where_clause
        .as_ref()
        .map(|predicate| quote!(.where_clause(#predicate)));

    let create_prefix = create_index_prefix(attr.unique, attr.concurrent, &index_name);
    let method_and_open = attr
        .method
        .as_ref()
        .map_or_else(|| "\"(".to_string(), |method| format!("\" USING {method}("));
    let column_list = index::quoted_column_list(&column_names);
    let close = attr.where_clause.as_ref().map_or_else(
        || ")".to_string(),
        |predicate| format!(") WHERE {predicate}"),
    );

    let index = Index {
        ident: struct_ident,
        vis: &input.vis,
        table: &table_type,
        name: &index_name,
        column_names: &column_names,
        unique: attr.unique,
        where_clause: attr.where_clause.as_deref(),
        items: quote! {
            /// Const DDL column definitions for the index
            pub const DDL_COLUMNS: &'static [#index_column_def] =
                &[#(#index_column_def::new(#column_names)),*];

            /// Const DDL index definition - single source of truth
            pub const DDL_INDEX: #index_def = #index_def::new(
                #table_type::DDL_TABLE.schema,
                #table_type::DDL_TABLE.name,
                #index_name,
                Self::DDL_COLUMNS
            )
            #unique_modifier
            #concurrent_modifier
            #method_modifier
            #where_modifier;
        },
        sql: quote! {
            #const_format::concatcp!(
                #create_prefix,
                <#table_type>::DDL_TABLE.schema,
                "\".\"",
                <#table_type as #sql_schema<'static, #schema_type, #value<'static>>>::NAME,
                #method_and_open,
                #column_list
                #close
            )
        },
        create_sql: quote!(Self::DDL_INDEX.into_index().create_index_sql()),
        name_scope: index::name_scope_of_table(&table_type, &index_name),
        value,
        schema_type,
    };
    let index_impls = index::generate_index(&index);
    let conflict_target = index::unique_index_conflict_target(&index);
    Ok(quote! {
        #index_impls
        #conflict_target

        // Snapshot DDL channel: exposes the full index definition (method /
        // where / concurrently) to `PostgresSchema::to_snapshot()`.
        impl #postgres_item_ddl for #struct_ident {
            const SNAPSHOT_INDEX: ::core::option::Option<#index_def> =
                ::core::option::Option::Some(Self::DDL_INDEX);
        }
    })
}

/// The struct's name in snake case, with `_idx` added unless it already ends
/// like the name of an index.
fn derived_index_name(struct_ident: &Ident) -> String {
    let name = heck::AsSnakeCase(struct_ident.to_string()).to_string();
    if name.ends_with("_idx") || name.ends_with("_index") {
        name
    } else {
        format!("{name}_idx")
    }
}

#[cfg(test)]
mod tests {
    use super::{IndexAttributes, create_index_prefix, postgres_index_attr_macro};
    use syn::{DeriveInput, parse_quote};

    #[test]
    fn create_index_prefix_places_concurrently_after_index() {
        assert_eq!(
            create_index_prefix(true, true, "users_email_idx"),
            "CREATE UNIQUE INDEX CONCURRENTLY \"users_email_idx\" ON \""
        );
    }

    #[test]
    fn create_index_prefix_escapes_physical_name() {
        assert_eq!(
            create_index_prefix(false, false, "users\"email"),
            "CREATE INDEX \"users\"\"email\" ON \""
        );
    }

    #[test]
    fn duplicate_partial_index_predicates_are_rejected() {
        assert!(
            syn::parse_str::<IndexAttributes>("where = \"active\", where = \"current\"").is_err()
        );
    }

    #[test]
    fn empty_partial_index_predicate_is_rejected() {
        assert!(syn::parse_str::<IndexAttributes>("where = \"  \"").is_err());
    }

    #[test]
    fn parses_explicit_index_name() {
        let attrs = syn::parse_str::<IndexAttributes>("name = \"users_by_email\"").unwrap();
        let upper = syn::parse_str::<IndexAttributes>("NAME = \"users_by_email\"").unwrap();

        assert_eq!(attrs.name.as_deref(), Some("users_by_email"));
        assert_eq!(upper.name.as_deref(), Some("users_by_email"));
    }

    #[test]
    fn rejects_empty_index_name() {
        let error = syn::parse_str::<IndexAttributes>("name = \"  \"")
            .err()
            .expect("empty name should fail");

        assert_eq!(error.to_string(), "PostgreSQL index `name` cannot be empty");
    }

    #[test]
    fn rejects_duplicate_index_names() {
        let error =
            syn::parse_str::<IndexAttributes>("name = \"users_by_email\", NAME = \"other_name\"")
                .err()
                .expect("duplicate name should fail");

        assert_eq!(error.to_string(), "PostgresIndex accepts `name` only once");
    }

    #[test]
    fn explicit_name_reaches_all_generated_index_metadata() {
        let attrs = syn::parse_str::<IndexAttributes>("name = \"users_by_email\"").unwrap();
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = postgres_index_attr_macro(&attrs, &input)
            .unwrap()
            .to_string();

        // DDL SQL, DDL_INDEX, DrizzleIndex::INDEX_NAME, SQLSchema::NAME and
        // SQLSchema::NAME_SCOPE.
        assert_eq!(expanded.matches("users_by_email").count(), 5);
        assert!(!expanded.contains("users_email_idx"));
    }

    #[test]
    fn omitted_name_keeps_derived_name() {
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = postgres_index_attr_macro(&IndexAttributes::default(), &input)
            .unwrap()
            .to_string();

        assert!(expanded.contains("users_email_idx"));
    }

    #[test]
    fn unique_index_is_not_a_named_constraint() {
        let attrs = syn::parse_str::<IndexAttributes>("unique").unwrap();
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = postgres_index_attr_macro(&attrs, &input)
            .unwrap()
            .to_string();

        assert!(expanded.contains("ConflictTarget"));
        assert!(!expanded.contains("NamedConstraint"));
    }
}
