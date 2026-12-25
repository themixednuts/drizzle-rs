//! The parts of `CREATE` statements that the dialects write alike.

use drizzle_migrations::attributes::ForeignKey;
use drizzle_types::Dialect;

use super::const_sql::ConstSql;
use super::names::table_name;
use super::table::columns::name_const;
use super::table::{Table, TableDialect, dialect};

/// What stands around a name. The `CREATE TABLE` of a SQLite migration has
/// backticks, and SQLite keeps the text of the statement.
const fn quote<D: TableDialect>() -> char {
    match dialect::<D>() {
        Dialect::PostgreSQL => '"',
        Dialect::SQLite | Dialect::MySQL => '`',
    }
}

pub fn quoted<D: TableDialect>(name: &str) -> String {
    let quote = quote::<D>();
    let name = name.replace(quote, &format!("{quote}{quote}"));
    format!("{quote}{name}{quote}")
}

pub fn quoted_list<D: TableDialect>(names: &[&str]) -> String {
    let names: Vec<_> = names.iter().map(|name| quoted::<D>(name)).collect();
    names.join(", ")
}

/// The quoted name of a table or view, with its schema unless that is the one
/// it is created in anyway.
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub fn qualified<D: TableDialect>(schema: Option<&str>, name: &str) -> String {
    let name = quoted::<D>(name);
    match schema.filter(|schema| *schema != D::DEFAULT_SCHEMA) {
        Some(schema) => format!("{}.{name}", quoted::<D>(schema)),
        None => name,
    }
}

pub fn constraint<D: TableDialect>(name: &str, definition: &str) -> ConstSql {
    format!("CONSTRAINT {} {definition}", quoted::<D>(name)).into()
}

/// The constraint up to its actions.
pub fn foreign_key<D: TableDialect>(table: &Table<D>, key: &ForeignKey) -> ConstSql {
    let columns = quoted_list::<D>(&table.column_names(&key.columns));
    let target_columns = key.target_columns.iter().map(|column| {
        let mut name = ConstSql::default();
        name.push_name(name_const::<D>(&key.target, column), quote::<D>());
        name
    });
    // As the migrations write it, so that both make the same text.
    let open = match dialect::<D>() {
        Dialect::MySQL => " (",
        Dialect::SQLite | Dialect::PostgreSQL => "(",
    };
    let mut sql = ConstSql::from("CONSTRAINT ");
    sql.append(D::foreign_key_name(table, key).quoted(quote::<D>()))
        .push(&format!(" FOREIGN KEY ({columns}) REFERENCES "))
        .append(table_name::<D>(&key.target, quote::<D>()))
        .push(open)
        .append(ConstSql::join(target_columns, ", "))
        .push(")");
    sql
}

/// A foreign key's action, unless it is the one the database takes anyway.
pub fn action(event: &str, action: Option<&str>) -> String {
    match action {
        None | Some("NO ACTION") => String::new(),
        Some(action) => format!(" {event} {action}"),
    }
}
