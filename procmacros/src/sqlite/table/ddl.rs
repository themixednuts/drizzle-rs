//! `CREATE TABLE` as a constant.
//!
//! It is the statement `drizzle_types::sqlite::ddl::TableSQL` writes for the
//! same table, so a table created from its struct and one created by a
//! migration are equal.

use drizzle_migrations::attributes::ForeignKey;
use drizzle_types::sqlite::SQLiteType;
use drizzle_types::sqlite::ddl::collation_sql;

use super::{Info, SQLite, generated_expression};
use crate::common::const_sql::ConstSQL;
use crate::common::ddl::{self, constraint, quoted, quoted_list};
use crate::common::table::columns::name_const;
use crate::common::table::{Table, TableDialect};

/// Whether the column's own clause makes it the primary key, and not a
/// constraint of the table.
fn is_inline_primary_key(table: &Table<SQLite>, field: &Info) -> bool {
    field.is_sole_primary_key && table.attrs.primary_key_name.is_none()
}

pub fn column(table: &Table<SQLite>, field: &Info) -> ConstSQL {
    let is_primary_key = is_inline_primary_key(table, field);
    let mut sql = ConstSQL::from(format!("{} ", quoted::<SQLite>(&field.column_name)));
    sql.push_const(SQLite::sql_type(field));
    if is_primary_key {
        sql.push(" PRIMARY KEY");
        if field.attrs.dialect.autoincrement {
            sql.push(" AUTOINCREMENT");
        }
    }
    if let Some(default) = field.default_sql() {
        sql.push(" DEFAULT ").append(default);
    }
    if let Some(generated) = &field.attrs.generated {
        let expression = generated_expression(generated);
        let kind = generated.kind();
        sql.push(&format!(" GENERATED ALWAYS AS {expression} {kind}"));
    }
    // The rowid is never NULL; any other primary key can be.
    let is_rowid = is_primary_key && field.stores(SQLiteType::Integer);
    if !field.is_nullable && !is_rowid {
        sql.push(" NOT NULL");
    }
    if field.is_unique() {
        sql.push(" UNIQUE");
    }
    if let Some(collation) = &field.attrs.collate {
        sql.push(&format!(" COLLATE {}", collation_sql(collation)));
    }
    sql
}

pub fn create_table(table: &Table<SQLite>) -> ConstSQL {
    let columns = table.fields.iter().map(|field| column(table, field));

    let key = table.primary_key_names();
    let is_table_key = key.len() > 1 || (key.len() == 1 && table.attrs.primary_key_name.is_some());
    let primary_key = is_table_key.then(|| {
        let name = table.attrs.primary_key_name.clone();
        constraint::<SQLite>(
            &name.unwrap_or_else(|| format!("{}_pk", table.name)),
            &format!("PRIMARY KEY({})", quoted_list::<SQLite>(&key)),
        )
    });
    let foreign_keys = table.foreign_keys.iter().map(|key| foreign_key(table, key));
    let uniques = table.attrs.unique.iter().map(|unique| {
        let columns = quoted_list::<SQLite>(&table.column_names(&unique.columns));
        constraint::<SQLite>(&table.unique_name(unique), &format!("UNIQUE({columns})"))
    });
    let checks = table.checks();
    let checks = checks
        .iter()
        .map(|check| constraint::<SQLite>(&check.name, &format!("CHECK({})", check.expr)));

    let mut sql = ConstSQL::from(format!(
        "CREATE TABLE {} (\n\t",
        quoted::<SQLite>(&table.name)
    ));
    sql.append(ConstSQL::join(
        columns
            .chain(primary_key)
            .chain(foreign_keys)
            .chain(uniques)
            .chain(checks),
        ",\n\t",
    ));
    let keys = &table.attrs.dialect;
    sql.push(match (keys.without_rowid, keys.strict) {
        (false, false) => "\n);",
        (true, false) => "\n) WITHOUT ROWID;",
        (false, true) => "\n) STRICT;",
        (true, true) => "\n) WITHOUT ROWID, STRICT;",
    });
    sql
}

fn foreign_key(table: &Table<SQLite>, key: &ForeignKey) -> ConstSQL {
    let mut sql = ddl::foreign_key(table, key);
    sql.push(&ddl::action("ON UPDATE", key.options.on_update))
        .push(&ddl::action("ON DELETE", key.options.on_delete));
    if key.options.initially_deferred {
        sql.push(" DEFERRABLE INITIALLY DEFERRED");
    }
    sql
}

pub fn foreign_key_name(table: &Table<SQLite>, key: &ForeignKey) -> ConstSQL {
    if let Some(name) = &key.options.name {
        return name.as_str().into();
    }
    let columns = table.column_names(&key.columns).join("_");
    let mut name = ConstSQL::from(format!("fk_{}_{columns}_", table.name));
    name.push_const(table_name(&key.target));
    for column in &key.target_columns {
        name.push("_")
            .push_const(name_const::<SQLite>(&key.target, column));
    }
    name.push("_fk");
    name
}

fn table_name(table: &impl quote::ToTokens) -> proc_macro2::TokenStream {
    quote::quote!(<#table as drizzle::core::DrizzleTable>::NAME)
}
