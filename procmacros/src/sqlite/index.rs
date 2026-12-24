use crate::common::index::{self, Index};
use crate::paths::{core as core_paths, ddl::sqlite as ddl_paths, sqlite as sqlite_paths};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Error, Expr, Meta, Result, Token, parse::Parse};

/// Attributes for the `SQLiteIndex` attribute macro.
/// Syntax: #[`SQLiteIndex`], #[SQLiteIndex(name = "users_email_idx")], or
/// #[SQLiteIndex(unique, where = "deleted = 0")].
#[derive(Clone, Default)]
pub struct IndexAttributes {
    pub name: Option<String>,
    pub unique: bool,
    pub where_clause: Option<String>,
}

impl Parse for IndexAttributes {
    fn parse(input: syn::parse::ParseStream) -> Result<Self> {
        let mut attrs = Self::default();

        if input.is_empty() {
            return Ok(attrs);
        }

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
                let predicate: syn::LitStr = input.parse()?;
                let value = predicate.value();
                if value.trim().is_empty() {
                    return Err(Error::new_spanned(
                        predicate,
                        "SQLite partial-index predicate cannot be empty",
                    ));
                }
                if attrs.where_clause.is_some() {
                    return Err(Error::new_spanned(
                        predicate,
                        "SQLite index accepts only one partial-index predicate",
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
                            "SQLite index `name` expects a string literal",
                        ));
                    };
                    let syn::Lit::Str(name) = &literal.lit else {
                        return Err(Error::new_spanned(
                            &literal.lit,
                            "SQLite index `name` expects a string literal",
                        ));
                    };
                    if attrs.name.is_some() {
                        return Err(Error::new_spanned(
                            name_value,
                            "SQLiteIndex accepts `name` only once",
                        ));
                    }
                    let value = name.value();
                    if value.trim().is_empty() {
                        return Err(Error::new_spanned(
                            name,
                            "SQLite index `name` cannot be empty",
                        ));
                    }
                    attrs.name = Some(value);
                }
                Meta::Path(path) if path.is_ident("unique") => {
                    attrs.unique = true;
                }
                _ => {
                    return Err(Error::new_spanned(
                        meta,
                        "Unrecognized SQLite index attribute; supported: `name = \"...\"`, `unique`, `where = \"...\"`",
                    ));
                }
            }
        }

        Ok(attrs)
    }
}

/// Generates the `SQLiteIndex` implementation
pub fn sqlite_index_attr_macro(attr: IndexAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let struct_ident = &input.ident;
    let is_unique = attr.unique;
    let (table_type, columns) = index::index_columns(input, "SQLiteIndex")?;

    let sql_schema = core_paths::sql_schema();
    let value = sqlite_paths::sqlite_value();
    let schema_type = sqlite_paths::sqlite_schema_type();
    let index_def = ddl_paths::index_def();
    let index_column_def = ddl_paths::index_column_def();
    let const_format = crate::common::paths::const_format();

    // Generate index name from struct name (e.g., UserEmailIdx -> user_email_idx)
    let index_name = attr.name.unwrap_or_else(|| {
        struct_ident
            .to_string()
            .chars()
            .enumerate()
            .fold(String::new(), |mut acc, (i, c)| {
                if i > 0 && c.is_uppercase() {
                    acc.push('_');
                }
                acc.push(c.to_lowercase().next().unwrap());
                acc
            })
    });
    let column_names: Vec<_> = columns
        .iter()
        .map(|(_, column)| index::column_name(column, &value))
        .collect();
    let table_name = quote! {
        <#table_type as #sql_schema<'static, #schema_type, #value<'static>>>::NAME
    };

    let unique_modifier = is_unique.then(|| quote!(.unique()));
    let where_modifier = attr
        .where_clause
        .as_ref()
        .map(|predicate| quote!(.where_clause(#predicate)));

    let unique_kw = if is_unique { "UNIQUE " } else { "" };
    let escaped_index_name = index_name.replace('"', "\"\"");
    let create_prefix = format!("CREATE {unique_kw}INDEX \"{escaped_index_name}\" ON \"");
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
        unique: is_unique,
        where_clause: attr.where_clause.as_deref(),
        items: quote! {
            /// Const DDL column definitions for the index
            pub const DDL_COLUMNS: &'static [#index_column_def] =
                &[#(#index_column_def::new(#column_names)),*];

            /// Const DDL index definition - single source of truth
            pub const DDL_INDEX: #index_def = #index_def::new(#table_name, #index_name)
                .columns(Self::DDL_COLUMNS)
                #unique_modifier
                #where_modifier;
        },
        sql: quote! {
            #const_format::concatcp!(#create_prefix, #table_name, "\" (", #column_list #close)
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
    })
}

#[cfg(test)]
mod tests {
    use super::{IndexAttributes, sqlite_index_attr_macro};
    use syn::{DeriveInput, parse_quote};

    #[test]
    fn rejects_duplicate_raw_partial_predicates() {
        assert!(
            syn::parse_str::<IndexAttributes>("where = \"deleted = 0\", where = \"archived = 0\"")
                .is_err()
        );
    }

    #[test]
    fn rejects_empty_partial_index_predicate() {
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

        assert_eq!(error.to_string(), "SQLite index `name` cannot be empty");
    }

    #[test]
    fn rejects_duplicate_index_names() {
        let error =
            syn::parse_str::<IndexAttributes>("name = \"users_by_email\", NAME = \"other_name\"")
                .err()
                .expect("duplicate name should fail");

        assert_eq!(error.to_string(), "SQLiteIndex accepts `name` only once");
    }

    #[test]
    fn explicit_name_reaches_all_generated_index_metadata() {
        let attrs = syn::parse_str::<IndexAttributes>("name = \"users_by_email\"").unwrap();
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = sqlite_index_attr_macro(attrs, &input).unwrap().to_string();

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
        let expanded = sqlite_index_attr_macro(IndexAttributes::default(), &input)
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
        let expanded = sqlite_index_attr_macro(attrs, &input).unwrap().to_string();

        assert!(expanded.contains("ConflictTarget"));
        assert!(!expanded.contains("NamedConstraint"));
    }
}
