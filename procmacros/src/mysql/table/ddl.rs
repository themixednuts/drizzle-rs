//! `CREATE TABLE` as a constant.
//!
//! Its constraints have the names a migration gives them.

use drizzle_migrations::attributes::ForeignKey;
use drizzle_migrations::attributes::mysql::{Column as ColumnKeys, Table as Keys};
use drizzle_types::mysql::names;

use super::{Info, MySQL};
use crate::common::const_sql::ConstSql;
use crate::common::ddl::{self, constraint, qualified, quoted, quoted_list};
use crate::common::table::{Table, TableDialect};
use crate::mysql::string_literal;

pub fn column(field: &Info) -> ConstSql {
    let ColumnKeys {
        auto_increment,
        charset,
        comment,
        on_update,
        ..
    } = &field.attrs.dialect;
    let mut sql = ConstSql::from(format!("{} ", quoted::<MySQL>(&field.column_name)));
    sql.push_const(MySQL::sql_type(field));
    if let Some(charset) = charset {
        sql.push(&format!(" CHARACTER SET {}", quoted::<MySQL>(charset)));
    }
    if let Some(collation) = &field.attrs.collate {
        sql.push(&format!(" COLLATE {}", quoted::<MySQL>(collation)));
    }
    if let Some(generated) = &field.attrs.generated {
        let expression = &generated.expression;
        let kind = generated.kind();
        sql.push(&format!(" GENERATED ALWAYS AS ({expression}) {kind}"));
    }
    if field.is_sole_primary_key {
        sql.push(" PRIMARY KEY");
    } else if field.is_unique() {
        sql.push(" UNIQUE");
    }
    if !field.is_nullable {
        sql.push(" NOT NULL");
    }
    if *auto_increment {
        sql.push(" AUTO_INCREMENT");
    }
    if let Some(default) = field.default_sql() {
        sql.push(&format!(" DEFAULT {default}"));
    }
    if let Some(value) = on_update {
        sql.push(&format!(" ON UPDATE {value}"));
    }
    if let Some(comment) = comment {
        sql.push(&format!(" COMMENT {}", string_literal(comment)));
    }
    sql
}

pub fn create_table(table: &Table<MySQL>) -> ConstSql {
    let columns = table.fields.iter().map(column);
    let key = table.primary_key_names();
    let primary_key =
        (key.len() > 1).then(|| format!("PRIMARY KEY ({})", quoted_list::<MySQL>(&key)).into());
    let foreign_keys = table.foreign_keys.iter().map(|key| foreign_key(table, key));
    let uniques = table.attrs.unique.iter().map(|unique| {
        let columns = quoted_list::<MySQL>(&table.column_names(&unique.columns));
        constraint::<MySQL>(&table.unique_name(unique), &format!("UNIQUE ({columns})"))
    });
    // A column's own CHECK may not mention another column, so all of them are
    // the table's.
    let checks = table.checks();
    let checks = checks
        .iter()
        .map(|check| constraint::<MySQL>(&check.name, &format!("CHECK ({})", check.expr)));

    let Keys {
        database,
        temporary,
        engine,
        charset,
        collate,
        comment,
    } = &table.attrs.dialect;
    let kind = if *temporary { "TEMPORARY " } else { "" };
    let name = qualified::<MySQL>(database.as_deref(), &table.name);
    let mut sql = ConstSql::from(format!("CREATE {kind}TABLE {name} ("));
    sql.append(ConstSql::join(
        columns
            .chain(primary_key)
            .chain(foreign_keys)
            .chain(uniques)
            .chain(checks),
        ", ",
    ));
    sql.push(")");
    let options = [
        ("ENGINE", engine),
        ("DEFAULT CHARACTER SET", charset),
        ("COLLATE", collate),
    ];
    for (option, value) in options {
        if let Some(value) = value {
            sql.push(&format!(" {option}={value}"));
        }
    }
    if let Some(comment) = comment.as_ref().or(table.comment.as_ref()) {
        sql.push(&format!(" COMMENT={}", string_literal(comment)));
    }
    sql.push(";");
    sql
}

fn foreign_key(table: &Table<MySQL>, key: &ForeignKey) -> ConstSql {
    let mut sql = ddl::foreign_key(table, key);
    sql.push(&ddl::action("ON DELETE", key.options.on_delete))
        .push(&ddl::action("ON UPDATE", key.options.on_update));
    sql
}

pub fn foreign_key_name(table: &Table<MySQL>, key: &ForeignKey) -> String {
    key.options.name.clone().unwrap_or_else(|| {
        names::foreign_key_name(&table.name, &table.foreign_key_name_columns(key))
    })
}
