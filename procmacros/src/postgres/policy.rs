//! `#[PostgresPolicy]`.

use drizzle_migrations::attributes::default_name;
use drizzle_migrations::attributes::postgres::PolicyAttributes;
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Error, Fields, Result, Type};

use super::table::Postgres;
use crate::common::const_sql::ConstSQL;
use crate::common::ddl::quoted;
use crate::common::generators::{attr_markers, name_scope_in_table};
use crate::common::names::table_name;
use crate::common::table::{TableDialect, option};

pub fn expand(attrs: PolicyAttributes, input: &DeriveInput) -> Result<TokenStream> {
    let PolicyAttributes {
        name,
        as_clause,
        for_clause,
        to,
        using,
        with_check,
        markers,
    } = attrs;
    let table = policy_table(input)?;
    let ident = &input.ident;
    let vis = &input.vis;
    let attrs = &input.attrs;
    let name = name.unwrap_or_else(|| default_name(ident));
    let schema_type = Postgres::schema_type();
    let value = Postgres::value_type();
    let markers = attr_markers("POLICY_", ident, &Postgres::module(), &markers);

    let mut sql = ConstSQL::from(format!("CREATE POLICY {} ON ", quoted::<Postgres>(&name)));
    sql.append(table_name::<Postgres>(table, Postgres::QUOTE))
        .push(&format!(" AS {}", as_clause.unwrap_or("PERMISSIVE")));
    if let Some(command) = for_clause {
        sql.push(&format!(" FOR {command}"));
    }
    if !to.is_empty() {
        let roles: Vec<_> = to.iter().map(|role| role_sql(role)).collect();
        sql.push(&format!(" TO {}", roles.join(", ")));
    }
    if let Some(condition) = &using {
        sql.push(&format!(" USING ({condition})"));
    }
    if let Some(condition) = &with_check {
        sql.push(&format!(" WITH CHECK ({condition})"));
    }
    sql.push(";");

    let name_scope = name_scope_in_table("policy", table, &name);
    let as_clause = option(as_clause);
    let for_clause = option(for_clause);
    let using = option(using);
    let with_check = option(with_check);
    let is_postgres_table = quote_spanned! {table.span()=>
        const _: () = {
            const fn is_postgres_table<T>()
            where
                T: drizzle::core::SQLTable<'static, #schema_type, #value<'static>>,
            {
            }
            is_postgres_table::<#table>();
        };
    };
    Ok(quote! {
        #markers
        #(#attrs)*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #vis struct #ident;

        impl #ident {
            pub const fn new() -> Self {
                Self
            }

            /// The `CREATE POLICY` statement.
            pub const fn ddl_sql() -> &'static str {
                <Self as drizzle::core::SQLSchema<'static, #schema_type, #value<'static>>>::SQL
            }
        }

        impl ::core::default::Default for #ident {
            fn default() -> Self {
                Self::new()
            }
        }

        impl drizzle::core::DrizzlePolicy for #ident {
            const POLICY_NAME: &'static str = #name;
            const AS_CLAUSE: ::core::option::Option<&'static str> = #as_clause;
            const FOR_CLAUSE: ::core::option::Option<&'static str> = #for_clause;
            const TO: &'static [&'static str] = &[#(#to),*];
            const USING: ::core::option::Option<&'static str> = #using;
            const WITH_CHECK: ::core::option::Option<&'static str> = #with_check;

            fn table_ref() -> &'static drizzle::core::TableRef {
                &<#table as drizzle::core::DrizzleTable>::TABLE_REF
            }
        }

        impl<'a> drizzle::core::SQLSchema<'a, #schema_type, #value<'a>> for #ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type = {
                static POLICY: #ident = #ident::new();
                #schema_type::Policy(&POLICY)
            };
            const SQL: &'static str = #sql;
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #name_scope;
        }

        impl<'a> drizzle::core::ToSQL<'a, #value<'a>> for #ident {
            fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                drizzle::core::SQL::raw(Self::ddl_sql())
            }
        }

        impl drizzle::core::SchemaItemTables for #ident {
            type Tables = drizzle::core::Nil;
        }

        #is_postgres_table
    })
}

/// The table in `struct UsersPolicy(Users);`.
fn policy_table(input: &DeriveInput) -> Result<&Type> {
    if let Data::Struct(data) = &input.data
        && let Fields::Unnamed(fields) = &data.fields
        && fields.unnamed.len() == 1
        && let table @ Type::Path(_) = &fields.unnamed[0].ty
    {
        return Ok(table);
    }
    Err(Error::new_spanned(
        input,
        "#[PostgresPolicy] needs a tuple struct with the policy's table: \
         `struct UsersPolicy(Users);`",
    ))
}

/// `PUBLIC` and the functions that name a role are keywords; a role that is
/// quoted would be another one.
fn role_sql(role: &str) -> String {
    const KEYWORDS: [&str; 4] = ["PUBLIC", "CURRENT_USER", "CURRENT_ROLE", "SESSION_USER"];
    let keyword = role.to_ascii_uppercase();
    if KEYWORDS.contains(&keyword.as_str()) {
        keyword
    } else {
        quoted::<Postgres>(role)
    }
}

#[cfg(test)]
mod tests {
    use super::role_sql;

    #[test]
    fn role_keywords_are_not_quoted() {
        assert_eq!(role_sql("public"), "PUBLIC");
        assert_eq!(role_sql("current_user"), "CURRENT_USER");
        assert_eq!(role_sql("Session_User"), "SESSION_USER");
        assert_eq!(role_sql("current_role"), "CURRENT_ROLE");
        assert_eq!(role_sql("app_user"), "\"app_user\"");
    }
}
