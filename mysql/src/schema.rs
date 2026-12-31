//! The statements and entities of a schema struct.
//!
//! Public only for code emitted by `drizzle-macros`, except for the
//! foreign-key check statements, which drivers run too.

use crate::common::{MySQLSchemaType, MySQLViewInfo};
use crate::index::MySQLIndexInfo;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use drizzle_core::{
    ColumnDialect, ColumnFlags, ColumnRef, ConstraintRef, ForeignKeyRef, MySQLValues,
    SQLConstraintKind, TableDialect, TableRef,
};
use drizzle_types::mysql::ddl::{
    CheckConstraint, Column, ForeignKey, Generated, GeneratedType, Index, InlineEnum, InlineType,
    MySQLEntity, PrimaryKey, ReferentialAction, Table, UniqueConstraint, View,
};

/// Saves the session's foreign-key check setting before
/// [`DISABLE_FOREIGN_KEY_CHECKS`].
///
/// A schema whose tables reference each other in a cycle cannot create them
/// one after another while `MySQL` checks that each reference exists, so its
/// `create_statements` create those tables with the checks off, the way
/// `mysqldump` does, and restore the setting after.
pub const SAVE_FOREIGN_KEY_CHECKS: &str =
    "SET @drizzle_foreign_key_checks = @@SESSION.foreign_key_checks";

/// Turns foreign-key checks off for the session; see
/// [`SAVE_FOREIGN_KEY_CHECKS`].
pub const DISABLE_FOREIGN_KEY_CHECKS: &str = "SET FOREIGN_KEY_CHECKS = 0";

/// Restores the setting [`SAVE_FOREIGN_KEY_CHECKS`] saved and forgets it.
/// With nothing saved it leaves the setting as it is, so a failed `create`
/// can always run it.
pub const RESTORE_FOREIGN_KEY_CHECKS: &str = "SET FOREIGN_KEY_CHECKS = \
     COALESCE(@drizzle_foreign_key_checks, @@SESSION.foreign_key_checks), \
     @drizzle_foreign_key_checks = NULL";

/// Renders the `CREATE VIEW` statement for a generated view.
///
/// Writes `CREATE [ALGORITHM=..] [SQL SECURITY ..] VIEW name AS definition
/// [WITH .. CHECK OPTION];`, with the name backtick-quoted and qualified by
/// its database when it has one. Returns an empty string for a view marked
/// `EXISTING`.
#[must_use]
pub fn create_view_sql(view: &dyn MySQLViewInfo) -> String {
    if view.is_existing() {
        return String::new();
    }

    let mut sql = String::from("CREATE ");
    if let Some(algorithm) = view.algorithm() {
        sql.push_str(&format!("ALGORITHM={} ", algorithm.sql()));
    }
    if let Some(security) = view.sql_security() {
        sql.push_str(&format!("SQL SECURITY {} ", security.sql()));
    }
    sql.push_str("VIEW ");
    if let Some(database) = drizzle_core::SQLTableInfo::schema(view) {
        push_identifier(&mut sql, database);
        sql.push('.');
    }
    push_identifier(&mut sql, drizzle_core::SQLTableInfo::name(view));
    sql.push_str(" AS ");
    sql.push_str(&view.definition_sql());
    if let Some(check_option) = view.check_option() {
        sql.push_str(&format!(" WITH {} CHECK OPTION", check_option.sql()));
    }
    sql.push(';');
    sql
}

fn flush_identifier(tokens: &mut Vec<String>, token: &mut String) {
    if !token.is_empty() {
        tokens.push(core::mem::take(token));
    }
}

fn identifier_tokens(sql: &str) -> Vec<String> {
    #[derive(Clone, Copy)]
    enum State {
        Unquoted,
        QuotedIdentifier,
        SingleQuotedString,
        DoubleQuotedString,
        LineComment,
        BlockComment,
    }

    let mut tokens = Vec::new();
    let mut token = String::new();
    let characters: Vec<_> = sql.chars().collect();
    let mut state = State::Unquoted;
    let mut index = 0;

    while index < characters.len() {
        let character = characters[index];
        match state {
            State::Unquoted => match character {
                '`' => {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::QuotedIdentifier;
                }
                '\'' => {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::SingleQuotedString;
                }
                '"' => {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::DoubleQuotedString;
                }
                '#' => {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::LineComment;
                }
                '-' if characters.get(index + 1) == Some(&'-')
                    && characters
                        .get(index + 2)
                        .is_none_or(|next| next.is_whitespace() || next.is_control()) =>
                {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::LineComment;
                    index += 1;
                }
                '/' if characters.get(index + 1) == Some(&'*') => {
                    flush_identifier(&mut tokens, &mut token);
                    state = State::BlockComment;
                    index += 1;
                }
                character if character.is_alphanumeric() || matches!(character, '_' | '$') => {
                    token.push(character);
                }
                _ => flush_identifier(&mut tokens, &mut token),
            },
            State::QuotedIdentifier => {
                if character == '`' {
                    if characters.get(index + 1) == Some(&'`') {
                        token.push('`');
                        index += 1;
                    } else {
                        flush_identifier(&mut tokens, &mut token);
                        state = State::Unquoted;
                    }
                } else {
                    token.push(character);
                }
            }
            State::SingleQuotedString | State::DoubleQuotedString => {
                let quote = match state {
                    State::SingleQuotedString => '\'',
                    State::DoubleQuotedString => '"',
                    _ => unreachable!(),
                };
                if character == '\\' {
                    index += usize::from(index + 1 < characters.len());
                } else if character == quote {
                    if characters.get(index + 1) == Some(&quote) {
                        index += 1;
                    } else {
                        state = State::Unquoted;
                    }
                }
            }
            State::LineComment => {
                if matches!(character, '\n' | '\r') {
                    state = State::Unquoted;
                }
            }
            State::BlockComment => {
                if character == '*' && characters.get(index + 1) == Some(&'/') {
                    state = State::Unquoted;
                    index += 1;
                }
            }
        }
        index += 1;
    }
    flush_identifier(&mut tokens, &mut token);
    tokens
}

/// The statements that create the items of a schema, each given with its own
/// `CREATE` statement: the tables, each after the tables it references and
/// followed by its indexes, and then the views.
///
/// An index that an `AUTO_INCREMENT` column needs is declared with its table.
///
/// Public only for code emitted by `drizzle-macros`.
///
/// # Errors
///
/// Returns a message if an index's table is not in the
/// schema, if no key or index starts with an `AUTO_INCREMENT` column, or if
/// the views reference each other in a cycle.
#[doc(hidden)]
pub fn create_statements(items: &[(MySQLSchemaType, &'static str)]) -> Result<Vec<String>, String> {
    let mut tables = BTreeMap::new();
    let mut indexes: Vec<(&dyn MySQLIndexInfo, &str)> = Vec::new();
    let mut views = Vec::new();
    for (item, sql) in items {
        match item {
            MySQLSchemaType::Table(table) => {
                tables.insert(table.qualified_name, (*table, Cow::Borrowed(*sql)));
            }
            MySQLSchemaType::Index(index) => indexes.push((*index, sql)),
            MySQLSchemaType::View(view) => views.push(*view),
        }
    }
    let table_of = |index: &dyn MySQLIndexInfo| index.table().qualified_name;
    if let Some((index, _)) = indexes
        .iter()
        .find(|(index, _)| !tables.contains_key(table_of(*index)))
    {
        return Err(format!(
            "MySQLSchema contains an index for table '{}', but not the table itself",
            table_of(*index)
        ));
    }
    for (name, (table, sql)) in &mut tables {
        let Some(column) = unkeyed_auto_increment(table) else {
            continue;
        };
        let position = indexes.iter().position(|(index, _)| {
            let first = index.key_parts().first();
            table_of(*index) == *name
                && first.is_some_and(|part| !part.is_expression && part.expression == column)
        });
        let Some(position) = position else {
            return Err(format!(
                "the AUTO_INCREMENT column '{column}' of table '{name}' must come first in a key \
                 or an index"
            ));
        };
        let (index, index_sql) = indexes.remove(position);
        *sql = Cow::Owned(with_index(table, sql, index, index_sql));
    }

    let mut statements = Vec::new();
    let mut create = |name: &str, sql: &str| {
        statements.push(sql.to_string());
        let own = indexes.iter().filter(|(index, _)| table_of(*index) == name);
        statements.extend(own.map(|(_, sql)| (*sql).to_string()));
    };
    while let Some(name) = tables
        .iter()
        .find(|(name, (table, _))| !references_any(table, name, &tables))
        .map(|(name, _)| *name)
    {
        if let Some((_, sql)) = tables.remove(name) {
            create(name, &sql);
        }
    }
    // The tables left reference each other in a cycle, or depend on tables
    // that do: no order satisfies every reference.
    if !tables.is_empty() {
        create("", SAVE_FOREIGN_KEY_CHECKS);
        create("", DISABLE_FOREIGN_KEY_CHECKS);
        for (name, (_, sql)) in &tables {
            create(name, sql);
        }
        create("", RESTORE_FOREIGN_KEY_CHECKS);
    }
    statements.extend(create_view_statements(&views)?);
    Ok(statements)
}

/// The `AUTO_INCREMENT` column of the table, if no key starts with it. A foreign
/// key counts, because it gets an index.
///
/// InnoDB creates such a table only together with an index that starts with the
/// column. MyISAM does not need one: it can count within the columns before it.
fn unkeyed_auto_increment(table: &TableRef) -> Option<&'static str> {
    if let TableDialect::MySQL {
        engine: Some(engine),
        ..
    } = table.dialect
        && engine.eq_ignore_ascii_case("MyISAM")
    {
        return None;
    }
    let column = table.columns.iter().find(|column| {
        matches!(
            column.dialect,
            ColumnDialect::MySQL {
                auto_increment: true,
                ..
            }
        )
    })?;
    let uniques = table
        .constraints
        .iter()
        .filter(|constraint| constraint.kind == SQLConstraintKind::Unique)
        .map(|constraint| constraint.columns);
    let foreign_keys = table.foreign_keys.iter().map(|key| key.source_columns);
    let mut keys = table
        .primary_key
        .iter()
        .map(|key| key.columns)
        .chain(uniques)
        .chain(foreign_keys);
    (!column.flags.contains(ColumnFlags::UNIQUE)
        && !keys.any(|key| key.first() == Some(&column.name)))
    .then_some(column.name)
}

/// The `CREATE TABLE` statement `sql` with the index in it.
fn with_index(table: &TableRef, sql: &str, index: &dyn MySQLIndexInfo, index_sql: &str) -> String {
    let mut name = String::new();
    if let Some(database) = table.schema {
        push_identifier(&mut name, database);
        name.push('.');
    }
    push_identifier(&mut name, table.name);
    // The options of `CREATE INDEX` say how to change a table in use.
    let lock = index.lock().map(|lock| format!(" LOCK={}", lock.sql()));
    let algorithm = index.algorithm();
    let algorithm = algorithm.map(|algorithm| format!(" ALGORITHM={}", algorithm.sql()));
    let mut definition = index_sql
        .trim_start_matches("CREATE ")
        .trim_end_matches(';');
    for option in [lock, algorithm].iter().flatten() {
        definition = definition.trim_end_matches(option.as_str());
    }
    let definition = definition.replacen(&format!(" ON {name}"), "", 1);
    sql.replacen(
        &format!("{name} ("),
        &format!("{name} (\n\t{definition},"),
        1,
    )
}

/// Whether a foreign key of `table`, whose qualified name is `name`,
/// references another of `tables`.
fn references_any<T>(table: &TableRef, name: &str, tables: &BTreeMap<&str, T>) -> bool {
    table.foreign_keys.iter().any(|key| {
        let target: Cow<'_, str> = if key.target_schema.is_empty() {
            key.target_table.into()
        } else {
            format!("{}.{}", key.target_schema, key.target_table).into()
        };
        target != name && tables.contains_key(&*target)
    })
}

/// The `CREATE VIEW` statements of the managed views of a schema, each after
/// the views it references.
///
/// Views marked `EXISTING` are skipped. A view counts as referencing another
/// when the other's name appears as an identifier in its definition.
fn create_view_statements(views: &[&'static dyn MySQLViewInfo]) -> Result<Vec<String>, String> {
    let mut pending: Vec<_> = views
        .iter()
        .copied()
        .filter(|view| !view.is_existing())
        .collect();
    pending.sort_by(|left, right| left.qualified_name().cmp(&right.qualified_name()));

    let mut statements = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let ready = pending.iter().position(|view| {
            let tokens = identifier_tokens(&view.definition_sql());
            !pending.iter().any(|candidate| {
                !core::ptr::eq(*view, *candidate)
                    && tokens.iter().any(|token| token == candidate.name())
            })
        });
        let Some(ready) = ready else {
            let names = pending
                .iter()
                .map(|view| view.qualified_name().into_owned())
                .collect::<Vec<_>>()
                .join(", ");
            let mut message = String::from("Cyclic view dependency detected in MySQLSchema: ");
            message.push_str(&names);
            return Err(message);
        };
        statements.push(create_view_sql(pending.remove(ready)));
    }
    Ok(statements)
}

fn push_identifier(sql: &mut String, identifier: &str) {
    sql.push('`');
    for character in identifier.chars() {
        if character == '`' {
            sql.push('`');
        }
        sql.push(character);
    }
    sql.push('`');
}

/// The entities the items of a schema make.
#[must_use]
pub fn entities(items: &[MySQLSchemaType]) -> Vec<MySQLEntity> {
    let mut entities = Vec::new();
    for item in items {
        match item {
            MySQLSchemaType::Table(table) => table_entities(table, &mut entities),
            MySQLSchemaType::Index(info) => entities.push(MySQLEntity::Index(index_entity(*info))),
            MySQLSchemaType::View(info) => entities.push(MySQLEntity::View(view_entity(*info))),
        }
    }
    entities
}

fn borrowed(names: &[&'static str]) -> Vec<Cow<'static, str>> {
    names.iter().copied().map(Cow::Borrowed).collect()
}

fn index_entity(info: &dyn MySQLIndexInfo) -> Index {
    let table = info.table();
    Index {
        database: table.schema.map(Cow::Borrowed),
        table: Cow::Borrowed(table.name),
        name: Cow::Borrowed(info.name()),
        columns: info.key_parts().to_vec(),
        unique: info.is_unique(),
        using: info.method(),
        algorithm: info.algorithm(),
        lock: info.lock(),
        comment: None,
        visible: None,
    }
}

fn view_entity(info: &dyn MySQLViewInfo) -> View {
    let mut view = View::new(info.name(), "");
    view.database = info.schema().map(Cow::Borrowed);
    view.definition = Some(info.definition_sql()).filter(|sql| !sql.is_empty());
    view.algorithm = info.algorithm();
    view.sql_security = info.sql_security();
    view.check_option = info.check_option();
    view.is_existing = info.is_existing();
    view
}

fn table_entities(table: &TableRef, entities: &mut Vec<MySQLEntity>) {
    let database = table.schema.map(Cow::Borrowed);
    let mut entity = Table::new(table.name);
    entity.database.clone_from(&database);
    if let TableDialect::MySQL {
        is_temporary,
        engine,
        charset,
        collate,
        comment,
    } = table.dialect
    {
        entity.temporary = is_temporary;
        entity.engine = engine.map(Cow::Borrowed);
        entity.charset = charset.map(Cow::Borrowed);
        entity.collation = collate.map(Cow::Borrowed);
        entity.comment = comment.map(Cow::Borrowed);
    }
    entities.push(MySQLEntity::Table(entity));

    let columns = table.columns.iter();
    entities.extend(columns.map(|column| MySQLEntity::Column(column_entity(table, column))));

    let key = table.columns.iter().filter(|column| column.primary_key());
    let key: Vec<_> = key.map(|column| Cow::Borrowed(column.name)).collect();
    if !key.is_empty() {
        entities.push(MySQLEntity::PrimaryKey(PrimaryKey {
            database,
            table: Cow::Borrowed(table.name),
            name: None,
            columns: key,
        }));
    }
    let foreign_keys = table.foreign_keys.iter();
    entities
        .extend(foreign_keys.map(|key| MySQLEntity::ForeignKey(foreign_key_entity(table, key))));
    for constraint in table.constraints {
        entities.extend(constraint_entity(table, constraint));
    }
}

fn column_entity(table: &TableRef, column: &ColumnRef) -> Column {
    let mut entity = Column::new(table.name, column.name, column.sql_type);
    entity.database = table.schema.map(Cow::Borrowed);
    entity.not_null = column.not_null();
    entity.primary_key = column.primary_key();
    entity.unique = column.unique();
    if let ColumnDialect::MySQL {
        auto_increment,
        default,
        generated_expression,
        generated_stored,
        charset,
        collate,
        on_update,
        comment,
        values,
    } = column.dialect
    {
        entity.autoincrement = auto_increment;
        entity.default = default.map(Cow::Borrowed);
        entity.on_update = on_update.map(Cow::Borrowed);
        entity.generated = generated_expression.map(|expression| Generated {
            expression: Cow::Borrowed(expression),
            generation_type: if generated_stored {
                GeneratedType::Stored
            } else {
                GeneratedType::Virtual
            },
        });
        entity.inline_type = values.map(|values| match values {
            MySQLValues::Enum(values) => InlineType::Enum(InlineEnum {
                values: borrowed(values),
            }),
            MySQLValues::Set(values) => InlineType::Set(InlineEnum {
                values: borrowed(values),
            }),
        });
        entity.charset = charset.map(Cow::Borrowed);
        entity.collation = collate.map(Cow::Borrowed);
        entity.comment = comment.map(Cow::Borrowed);
    }
    entity
}

fn foreign_key_entity(table: &TableRef, key: &ForeignKeyRef) -> ForeignKey {
    ForeignKey {
        database: table.schema.map(Cow::Borrowed),
        table: Cow::Borrowed(table.name),
        name: Cow::Borrowed(key.name),
        columns: borrowed(key.source_columns),
        foreign_database: Some(key.target_schema)
            .filter(|schema| !schema.is_empty())
            .map(Cow::Borrowed),
        foreign_table: Cow::Borrowed(key.target_table),
        foreign_columns: borrowed(key.target_columns),
        on_delete: key.on_delete.and_then(ReferentialAction::from_sql),
        on_update: key.on_update.and_then(ReferentialAction::from_sql),
    }
}

/// The entity of a constraint that has no metadata of its own, as columns and
/// foreign keys have.
fn constraint_entity(table: &TableRef, constraint: &ConstraintRef) -> Option<MySQLEntity> {
    let database = table.schema.map(Cow::Borrowed);
    let table = Cow::Borrowed(table.name);
    let name = Cow::Borrowed(constraint.name?);
    match constraint.kind {
        SQLConstraintKind::Unique => Some(MySQLEntity::UniqueConstraint(UniqueConstraint {
            database,
            table,
            name,
            columns: borrowed(constraint.columns),
        })),
        SQLConstraintKind::Check => Some(MySQLEntity::CheckConstraint(CheckConstraint {
            database,
            table,
            name,
            expression: Cow::Borrowed(constraint.check_expression?),
            enforced: None,
        })),
        SQLConstraintKind::PrimaryKey | SQLConstraintKind::ForeignKey => None,
    }
}
