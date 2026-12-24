use crate::common::index::{self, Index};
use crate::paths::{core as core_paths, mysql as mysql_paths};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, Error, ExprPath, Field, Meta, Result, Token, parse::Parse};

/// Options accepted by `MySQLIndex`.
#[derive(Clone, Default)]
pub struct IndexAttributes {
    pub name: Option<String>,
    pub unique: bool,
    pub using: Option<String>,
    pub algorithm: Option<String>,
    pub lock: Option<String>,
}

#[derive(Clone, Copy)]
enum IndexOrder {
    Asc,
    Desc,
}

struct IndexKeyPart {
    column: ExprPath,
    prefix: Option<u32>,
    order: Option<IndexOrder>,
    expression: Option<String>,
}

impl Parse for IndexAttributes {
    fn parse(input: syn::parse::ParseStream<'_>) -> Result<Self> {
        let mut attrs = Self::default();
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
                let keyword = input.parse::<Token![where]>()?;
                return Err(Error::new_spanned(
                    keyword,
                    "MySQL does not support partial indexes; remove `where = ...`",
                ));
            }

            let meta: Meta = input.parse()?;
            match meta {
                Meta::NameValue(name_value)
                    if name_value
                        .path
                        .get_ident()
                        .is_some_and(|ident| ident.to_string().eq_ignore_ascii_case("name")) =>
                {
                    set_name(&mut attrs.name, &name_value)?;
                }
                Meta::Path(path)
                    if path
                        .get_ident()
                        .is_some_and(|ident| ident.to_string().eq_ignore_ascii_case("unique")) =>
                {
                    if attrs.unique {
                        return Err(Error::new_spanned(
                            path,
                            "MySQLIndex accepts `unique` only once",
                        ));
                    }
                    attrs.unique = true;
                }
                Meta::NameValue(name_value)
                    if name_value
                        .path
                        .get_ident()
                        .is_some_and(|ident| ident.to_string().eq_ignore_ascii_case("using")) =>
                {
                    set_option(&mut attrs.using, &name_value, "using", &["btree", "hash"])?;
                }
                Meta::NameValue(name_value)
                    if name_value.path.get_ident().is_some_and(|ident| {
                        ident.to_string().eq_ignore_ascii_case("algorithm")
                    }) =>
                {
                    set_option(
                        &mut attrs.algorithm,
                        &name_value,
                        "algorithm",
                        &["default", "inplace", "copy"],
                    )?;
                }
                Meta::NameValue(name_value)
                    if name_value
                        .path
                        .get_ident()
                        .is_some_and(|ident| ident.to_string().eq_ignore_ascii_case("lock")) =>
                {
                    set_option(
                        &mut attrs.lock,
                        &name_value,
                        "lock",
                        &["default", "none", "shared", "exclusive"],
                    )?;
                }
                Meta::Path(path)
                    if path.get_ident().is_some_and(|ident| {
                        matches!(
                            ident.to_string().to_ascii_lowercase().as_str(),
                            "concurrent" | "concurrently"
                        )
                    }) =>
                {
                    return Err(Error::new_spanned(
                        path,
                        "MySQL does not support `concurrent` indexes",
                    ));
                }
                unsupported => {
                    return Err(Error::new_spanned(
                        unsupported,
                        "unsupported MySQL index option; accepted options are `name`, `unique`, `using`, `algorithm`, and `lock`",
                    ));
                }
            }
        }

        Ok(attrs)
    }
}

fn set_name(slot: &mut Option<String>, name_value: &syn::MetaNameValue) -> Result<()> {
    let syn::Expr::Lit(literal) = &name_value.value else {
        return Err(Error::new_spanned(
            &name_value.value,
            "MySQL index `name` expects a string literal",
        ));
    };
    let syn::Lit::Str(name) = &literal.lit else {
        return Err(Error::new_spanned(
            &literal.lit,
            "MySQL index `name` expects a string literal",
        ));
    };
    if slot.is_some() {
        return Err(Error::new_spanned(
            name_value,
            "MySQLIndex accepts `name` only once",
        ));
    }
    let value = name.value();
    if value.trim().is_empty() {
        return Err(Error::new_spanned(
            name,
            "MySQL index `name` cannot be empty",
        ));
    }
    *slot = Some(value);
    Ok(())
}

fn set_option(
    slot: &mut Option<String>,
    name_value: &syn::MetaNameValue,
    name: &str,
    accepted: &[&str],
) -> Result<()> {
    let syn::Expr::Lit(literal) = &name_value.value else {
        return Err(Error::new_spanned(
            &name_value.value,
            format!("MySQL index `{name}` expects a string literal"),
        ));
    };
    let syn::Lit::Str(value) = &literal.lit else {
        return Err(Error::new_spanned(
            &literal.lit,
            format!("MySQL index `{name}` expects a string literal"),
        ));
    };
    if slot.is_some() {
        return Err(Error::new_spanned(
            name_value,
            format!("MySQLIndex accepts `{name}` only once"),
        ));
    }
    let normalized = value.value().to_ascii_lowercase();
    if !accepted.contains(&normalized.as_str()) {
        return Err(Error::new_spanned(
            value,
            format!(
                "invalid MySQL index `{name}`; supported values: {}",
                accepted.join(", ")
            ),
        ));
    }
    *slot = Some(normalized);
    Ok(())
}

/// Generate the driver-neutral implementation for a MySQL index declaration.
pub fn mysql_index_attr_macro(attr: IndexAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let struct_ident = &input.ident;
    let (table_type, columns) = index::index_columns(input, "MySQLIndex")?;
    let columns = columns
        .into_iter()
        .map(|(field, column)| key_part(field, column))
        .collect::<Result<Vec<_>>>()?;

    let expr = core_paths::expr();
    let const_format = crate::common::paths::const_format();

    let mysql_value = mysql_paths::mysql_value();
    let mysql_index_column = quote!(drizzle::mysql::traits::MySQLIndexColumn);
    let mysql_column = quote!(drizzle::mysql::traits::MySQLColumn);
    let mysql_table = quote!(drizzle::mysql::traits::MySQLTable);
    let index_name = attr
        .name
        .clone()
        .unwrap_or_else(|| heck::AsSnakeCase(struct_ident.to_string()).to_string());
    let unique_keyword = if attr.unique { "UNIQUE " } else { "" };
    let using_sql = attr
        .using
        .as_deref()
        .map(|using| format!(" USING {}", using.to_ascii_uppercase()))
        .unwrap_or_default();
    let escaped_index_name = index_name.replace('`', "``");
    let create_prefix =
        format!("CREATE {unique_keyword}INDEX `{escaped_index_name}`{using_sql} ON ");
    let algorithm_sql = attr
        .algorithm
        .as_deref()
        .map(|algorithm| format!(" ALGORITHM={}", algorithm.to_ascii_uppercase()))
        .unwrap_or_default();
    let lock_sql = attr
        .lock
        .as_deref()
        .map(|lock| format!(" LOCK={}", lock.to_ascii_uppercase()))
        .unwrap_or_default();
    let ddl_suffix = format!("){algorithm_sql}{lock_sql};");

    let column_names: Vec<_> = columns
        .iter()
        .map(|part| index::column_name(&part.column, &mysql_value))
        .collect();
    let column_sql_parts: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let separator = if index == 0 { "" } else { ", " };
            let order = match part.order {
                None => "",
                Some(IndexOrder::Asc) => " ASC",
                Some(IndexOrder::Desc) => " DESC",
            };
            if let Some(expression) = &part.expression {
                let sql = format!("({expression}){order}");
                quote!(#separator, #sql)
            } else {
                let column = &part.column;
                let suffix = part
                    .prefix
                    .map_or_else(|| order.to_string(), |length| format!("({length}){order}"));
                let column_name = if part.prefix.is_some() {
                    quote! {{
                        const fn column_ddl_name<C>(_: &C) -> &'static str
                        where
                            C: #mysql_column<'static>,
                    <C as #expr::Expr<'static, #mysql_value<'static>>>::SQLType:
                                drizzle::mysql::index::IndexPrefixType,
                        {
                            C::DDL_NAME
                        }
                        column_ddl_name(&#column)
                    }}
                } else {
                    quote! {{
                        const fn column_ddl_name<C>(_: &C) -> &'static str
                        where
                            C: #mysql_column<'static> + #mysql_index_column,
                        {
                            C::DDL_NAME
                        }
                        column_ddl_name(&#column)
                    }}
                };
                quote!(#separator, #column_name, #suffix)
            }
        })
        .collect();
    let key_parts: Vec<_> = columns
        .iter()
        .map(|part| {
            let order = match part.order {
                None => quote!(::core::option::Option::None),
                Some(IndexOrder::Asc) => quote!(::core::option::Option::Some(
                    drizzle::mysql::index::IndexOrder::Asc
                )),
                Some(IndexOrder::Desc) => quote!(::core::option::Option::Some(
                    drizzle::mysql::index::IndexOrder::Desc
                )),
            };
            if let Some(expression) = &part.expression {
                quote!(drizzle::mysql::index::IndexKeyPart::Expression {
                    sql: #expression,
                    order: #order,
                })
            } else {
                let name = index::column_name(&part.column, &mysql_value);
                let length = part.prefix.map_or_else(
                    || quote!(::core::option::Option::None),
                    |length| quote!(::core::option::Option::Some(#length)),
                );
                quote!(drizzle::mysql::index::IndexKeyPart::Column {
                    name: #name,
                    length: #length,
                    order: #order,
                })
            }
        })
        .collect();
    let const_sql = quote! {
        #const_format::concatcp!(
            #create_prefix,
            <#table_type as #mysql_table<'static>>::DDL_QUALIFIED_NAME,
            "(",
            #(#column_sql_parts,)*
            #ddl_suffix
        )
    };

    let method = match attr.using.as_deref() {
        Some("btree") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexMethod::BTree
        )),
        Some("hash") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexMethod::Hash
        )),
        None => quote!(::core::option::Option::None),
        Some(_) => unreachable!("validated MySQL index method"),
    };
    let algorithm = match attr.algorithm.as_deref() {
        Some("default") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexAlgorithm::Default
        )),
        Some("inplace") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexAlgorithm::Inplace
        )),
        Some("copy") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexAlgorithm::Copy
        )),
        None => quote!(::core::option::Option::None),
        Some(_) => unreachable!("validated MySQL index algorithm"),
    };
    let lock = match attr.lock.as_deref() {
        Some("default") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexLock::Default
        )),
        Some("none") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexLock::None
        )),
        Some("shared") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexLock::Shared
        )),
        Some("exclusive") => quote!(::core::option::Option::Some(
            drizzle::mysql::index::MySQLIndexLock::Exclusive
        )),
        None => quote!(::core::option::Option::None),
        Some(_) => unreachable!("validated MySQL index lock"),
    };

    let index_impls = index::generate_index(&Index {
        ident: struct_ident,
        vis: &input.vis,
        table: &table_type,
        name: &index_name,
        column_names: &column_names,
        unique: attr.unique,
        where_clause: None,
        value: mysql_value,
        schema_type: mysql_paths::mysql_schema_type(),
        items: quote! {
            pub const KEY_PARTS: &'static [drizzle::mysql::index::IndexKeyPart] = &[#(#key_parts),*];
            pub const DDL_SQL: &'static str = #const_sql;
            pub const METHOD: ::core::option::Option<drizzle::mysql::index::MySQLIndexMethod> = #method;
            pub const ALGORITHM: ::core::option::Option<drizzle::mysql::index::MySQLIndexAlgorithm> = #algorithm;
            pub const LOCK: ::core::option::Option<drizzle::mysql::index::MySQLIndexLock> = #lock;
        },
        sql: quote!(Self::DDL_SQL),
        create_sql: quote!(::std::borrow::ToOwned::to_owned(Self::DDL_SQL)),
        // MySQL index names are unique per table.
        name_scope: quote! {
            ::core::option::Option::Some((
                #const_format::concatcp!(
                    "index on ",
                    <#table_type as drizzle::core::DrizzleTable>::TABLE_REF.name
                ),
                #index_name,
            ))
        },
    });

    Ok(quote! {
        #index_impls

        impl drizzle::mysql::index::__private::MySQLSchemaItemSealed for #struct_ident {}

        impl drizzle::mysql::index::MySQLSchemaItemMetadata for #struct_ident {
            const INDEX_KEY_PARTS: &'static [drizzle::mysql::index::IndexKeyPart] = Self::KEY_PARTS;
            const INDEX_METHOD: ::core::option::Option<drizzle::mysql::index::MySQLIndexMethod> = Self::METHOD;
            const INDEX_ALGORITHM: ::core::option::Option<drizzle::mysql::index::MySQLIndexAlgorithm> = Self::ALGORITHM;
            const INDEX_LOCK: ::core::option::Option<drizzle::mysql::index::MySQLIndexLock> = Self::LOCK;
        }
    })
}

/// Reads the `#[index(...)]` options of one key part.
fn key_part(field: &Field, column: ExprPath) -> Result<IndexKeyPart> {
    let mut part = IndexKeyPart {
        column,
        prefix: None,
        order: None,
        expression: None,
    };
    for attr in &field.attrs {
        if !attr.path().is_ident("index") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("asc") || meta.path.is_ident("desc") {
                if part.order.is_some() {
                    return Err(meta.error("MySQL index key part accepts one direction"));
                }
                part.order = Some(if meta.path.is_ident("asc") {
                    IndexOrder::Asc
                } else {
                    IndexOrder::Desc
                });
                return Ok(());
            }
            if meta.path.is_ident("prefix") {
                if part.prefix.is_some() {
                    return Err(meta.error(
                        "MySQL index key part accepts `prefix` only once",
                    ));
                }
                let value: syn::LitInt = meta.value()?.parse()?;
                let length = value.base10_parse::<u32>()?;
                if length == 0 {
                    return Err(Error::new_spanned(
                        value,
                        "MySQL index prefix length must be greater than zero",
                    ));
                }
                part.prefix = Some(length);
                return Ok(());
            }
            if meta.path.is_ident("expr") {
                if part.expression.is_some() {
                    return Err(meta.error(
                        "MySQL index key part accepts `expr` only once",
                    ));
                }
                let value: syn::LitStr = meta.value()?.parse()?;
                let expression = value.value();
                if expression.trim().is_empty() {
                    return Err(Error::new_spanned(
                        value,
                        "MySQL index expression cannot be empty",
                    ));
                }
                part.expression = Some(expression.trim().to_string());
                return Ok(());
            }
            Err(meta.error(
                "unsupported MySQL index key-part option; accepted options are `expr`, `prefix`, `asc`, and `desc`",
            ))
        })?;
    }
    if part.expression.is_some() && part.prefix.is_some() {
        return Err(Error::new_spanned(
            &field.ty,
            "MySQL functional index expressions cannot have a prefix length",
        ));
    }
    Ok(part)
}

#[cfg(test)]
mod tests {
    use super::{IndexAttributes, mysql_index_attr_macro};
    use syn::{DeriveInput, parse_quote};

    #[test]
    fn parses_case_insensitive_explicit_index_name() {
        let lower = syn::parse_str::<IndexAttributes>("name = \"users_by_email\"").unwrap();
        let upper = syn::parse_str::<IndexAttributes>("NAME = \"users_by_email\"").unwrap();

        assert_eq!(lower.name.as_deref(), Some("users_by_email"));
        assert_eq!(upper.name.as_deref(), Some("users_by_email"));
    }

    #[test]
    fn rejects_empty_index_name() {
        let error = syn::parse_str::<IndexAttributes>("NAME = \"  \"")
            .err()
            .expect("empty name should fail");

        assert_eq!(error.to_string(), "MySQL index `name` cannot be empty");
    }

    #[test]
    fn rejects_case_insensitive_duplicate_index_names() {
        let error =
            syn::parse_str::<IndexAttributes>("name = \"users_by_email\", NAME = \"other_name\"")
                .err()
                .expect("duplicate name should fail");

        assert_eq!(error.to_string(), "MySQLIndex accepts `name` only once");
    }

    #[test]
    fn explicit_name_reaches_all_generated_index_metadata() {
        let attrs = syn::parse_str::<IndexAttributes>("NAME = \"users_by_email\"").unwrap();
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = mysql_index_attr_macro(attrs, &input).unwrap().to_string();

        // DDL_SQL, DrizzleIndex::INDEX_NAME, SQLSchema::NAME and
        // SQLSchema::NAME_SCOPE.
        assert_eq!(expanded.matches("users_by_email").count(), 4);
        assert!(!expanded.contains("users_email_idx"));
    }

    #[test]
    fn omitted_name_keeps_derived_name() {
        let input: DeriveInput = parse_quote! {
            pub struct UsersEmailIdx(Users::email);
        };
        let expanded = mysql_index_attr_macro(IndexAttributes::default(), &input)
            .unwrap()
            .to_string();

        assert!(expanded.contains("users_email_idx"));
    }
}
