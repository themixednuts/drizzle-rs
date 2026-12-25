//! `CREATE TABLE` as a constant.
//!
//! It is the statement `drizzle_types::postgres::ddl::TableSql` writes for the
//! same table, so a table created from its struct and one created by a
//! migration are equal.

use drizzle_migrations::attributes::postgres::{Identity, Table as Keys};
use drizzle_migrations::attributes::{ForeignKey, UniqueConstraint};
use drizzle_types::postgres::names;
use proc_macro2::TokenStream;
use quote::quote;

use super::{Info, Postgres};
use crate::common::const_sql::ConstSql;
use crate::common::ddl::{self, constraint, qualified, quoted, quoted_list};
use crate::common::table::{Table, TableDialect};

pub fn column(field: &Info) -> ConstSql {
    let mut sql = ConstSql::from(format!("{} ", quoted::<Postgres>(&field.column_name)));
    sql.push_const(field.ddl_type());
    if field.sql.is_array {
        sql.push("[]");
    }
    if let Some(collation) = &field.attrs.collate {
        sql.push(&format!(" COLLATE {}", quoted::<Postgres>(collation)));
    }
    if let Some(identity) = field.identity() {
        sql.push(&identity_clause(identity));
    }
    if let Some(generated) = &field.attrs.generated {
        let expression = &generated.expression;
        let kind = generated.kind();
        sql.push(&format!(" GENERATED ALWAYS AS ({expression}) {kind}"));
    }
    if let Some(default) = field.default_sql() {
        sql.push(" DEFAULT ").append(default);
    }
    if !field.is_nullable && !field.is_serial() {
        sql.push(" NOT NULL");
    }
    sql
}

fn identity_clause(identity: &Identity) -> String {
    let mode = if identity.by_default {
        "BY DEFAULT"
    } else {
        "ALWAYS"
    };
    let cache = identity.cache.map(|cache| cache.to_string());
    let options = [
        ("INCREMENT BY", &identity.increment),
        ("MINVALUE", &identity.min_value),
        ("MAXVALUE", &identity.max_value),
        ("START WITH", &identity.start),
        ("CACHE", &cache),
    ];
    let mut options: Vec<_> = options
        .into_iter()
        .filter_map(|(option, value)| Some(format!("{option} {}", value.as_ref()?)))
        .collect();
    if identity.cycle {
        options.push("CYCLE".to_owned());
    }
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(" ({})", options.join(" "))
    };
    format!(" GENERATED {mode} AS IDENTITY{options}")
}

/// The `IdentityDef` of a column. PostgreSQL names the sequence after the
/// column.
pub fn identity(table: &Table<Postgres>, column: &str, identity: &Identity) -> TokenStream {
    let sequence = format!("{}_{column}_seq", table.name);
    let schema = Postgres::schema(table);
    let mode = if identity.by_default {
        quote!(ByDefault)
    } else {
        quote!(Always)
    };
    let increment = identity.increment.iter();
    let min_value = identity.min_value.iter();
    let max_value = identity.max_value.iter();
    let start = identity.start.iter();
    let cache = identity.cache.iter();
    let cycle = identity.cycle.then(|| quote!(.cycle()));
    quote! {
        drizzle::ddl::postgres::ddl::IdentityDef::new(
            #sequence,
            drizzle::ddl::postgres::ddl::IdentityType::#mode,
        )
        .schema(#schema)
        #(.increment(#increment))*
        #(.min_value(#min_value))*
        #(.max_value(#max_value))*
        #(.start_with(#start))*
        #(.cache(#cache))*
        #cycle
    }
}

pub fn create_table(table: &Table<Postgres>) -> ConstSql {
    let columns = table.fields.iter().map(column);
    let key = table.primary_key_names();
    let primary_key = (!key.is_empty()).then(|| {
        let key = format!("PRIMARY KEY({})", quoted_list::<Postgres>(&key));
        match &table.attrs.primary_key_name {
            Some(name) => constraint::<Postgres>(name, &key),
            None => key.into(),
        }
    });
    let foreign_keys = table.foreign_keys.iter().map(|key| foreign_key(table, key));
    let column_uniques = table
        .fields
        .iter()
        .filter(|field| field.is_unique())
        .filter_map(|field| {
            let name = table.default_unique_name(&[&field.column_name]);
            let is_repeated = table.attrs.unique.iter().any(|unique| {
                *unique.columns == [field.ident.clone()] && table.unique_name(unique) == name
            });
            let columns = quoted::<Postgres>(&field.column_name);
            (!is_repeated).then(|| constraint::<Postgres>(&name, &format!("UNIQUE({columns})")))
        });
    let uniques = table.attrs.unique.iter().map(|key| unique(table, key));
    let checks = table.checks();
    let checks = checks
        .iter()
        .map(|check| constraint::<Postgres>(&check.name, &format!("CHECK ({})", check.expr)));

    let Keys {
        schema,
        unlogged,
        temporary,
        inherits,
        tablespace,
        rls: _,
    } = &table.attrs.dialect;
    let kind = match (temporary, unlogged) {
        (true, _) => "TEMPORARY ",
        (_, true) => "UNLOGGED ",
        _ => "",
    };
    let name = qualified::<Postgres>(schema.as_deref(), &table.name);
    let mut sql = ConstSql::from(format!("CREATE {kind}TABLE {name} (\n\t"));
    sql.append(ConstSql::join(
        columns
            .chain(primary_key)
            .chain(foreign_keys)
            .chain(column_uniques)
            .chain(uniques)
            .chain(checks),
        ",\n\t",
    ));
    sql.push("\n)");
    if let Some(parent) = inherits {
        let parent: Vec<_> = parent.split('.').map(quoted::<Postgres>).collect();
        sql.push(&format!(" INHERITS ({})", parent.join(".")));
    }
    if let Some(tablespace) = tablespace {
        sql.push(&format!(" TABLESPACE {}", quoted::<Postgres>(tablespace)));
    }
    sql.push(";");
    sql
}

fn deferrable(is_deferrable: bool, initially_deferred: bool) -> &'static str {
    match (is_deferrable, initially_deferred) {
        (_, true) => " DEFERRABLE INITIALLY DEFERRED",
        (true, false) => " DEFERRABLE",
        (false, false) => "",
    }
}

fn unique(table: &Table<Postgres>, unique: &UniqueConstraint) -> ConstSql {
    let columns = quoted_list::<Postgres>(&table.column_names(&unique.columns));
    let nulls = if unique.nulls_not_distinct {
        " NULLS NOT DISTINCT"
    } else {
        ""
    };
    let deferrable = deferrable(unique.is_deferrable(), unique.initially_deferred);
    constraint::<Postgres>(
        &table.unique_name(unique),
        &format!("UNIQUE{nulls}({columns}){deferrable}"),
    )
}

fn foreign_key(table: &Table<Postgres>, key: &ForeignKey) -> ConstSql {
    let mut sql = ddl::foreign_key(table, key);
    sql.push(&ddl::action("ON DELETE", key.options.on_delete))
        .push(&ddl::action("ON UPDATE", key.options.on_update))
        .push(deferrable(
            key.options.is_deferrable(),
            key.options.initially_deferred,
        ));
    sql
}

pub fn foreign_key_name(table: &Table<Postgres>, key: &ForeignKey) -> String {
    key.options.name.clone().unwrap_or_else(|| {
        names::foreign_key_name(&table.name, &table.foreign_key_name_columns(key))
    })
}
