//! The entities of a schema struct, which migrations compare.
//!
//! Public only for code emitted by `drizzle-macros`.

use crate::common::{SQLiteIndexInfo, SQLiteSchemaType};
use crate::prelude::*;

use drizzle_core::{
    ColumnDialect, ColumnRef, ConstraintRef, ForeignKeyRef, SQLConstraintKind, TableDialect,
    TableRef,
};
use drizzle_types::sqlite::ddl::{
    CheckConstraint, Column, ForeignKey, Generated, GeneratedType, Index, IndexColumn, PrimaryKey,
    SQLiteEntity, Table, UniqueConstraint, View,
};

/// The entities the items of a schema make.
#[must_use]
pub fn entities(items: &[SQLiteSchemaType]) -> Vec<SQLiteEntity> {
    let mut entities = Vec::new();
    for item in items {
        match item {
            SQLiteSchemaType::Table(table) => table_entities(table, &mut entities),
            SQLiteSchemaType::Index(index) => entities.push(SQLiteEntity::Index(entity(*index))),
            SQLiteSchemaType::View(info) => {
                let mut view = View::new(info.name());
                view.definition = Some(info.definition_sql()).filter(|sql| !sql.is_empty());
                view.is_existing = info.is_existing();
                entities.push(SQLiteEntity::View(view));
            }
            SQLiteSchemaType::Trigger => {}
        }
    }
    entities
}

fn entity(info: &dyn SQLiteIndexInfo) -> Index {
    let columns = info.key_parts().iter().copied().map(IndexColumn::from);
    let mut index = Index::new(info.table().name, info.name(), columns.collect());
    index.is_unique = info.is_unique();
    index.where_clause = info.where_clause().map(Cow::Borrowed);
    index
}

fn table_entities(table: &TableRef, entities: &mut Vec<SQLiteEntity>) {
    let mut entity = Table::new(table.name);
    if let TableDialect::SQLite {
        without_rowid,
        strict,
    } = table.dialect
    {
        entity.without_rowid = without_rowid;
        entity.strict = strict;
    }
    entities.push(SQLiteEntity::Table(entity));

    for column in table.columns {
        entities.push(SQLiteEntity::Column(column_entity(table.name, column)));
        if column.unique() {
            entities.push(SQLiteEntity::UniqueConstraint(
                UniqueConstraint::from_strings(
                    table.name.to_string(),
                    format!("{}_{}_unique", table.name, column.name),
                    Vec::from([column.name.to_string()]),
                ),
            ));
        }
    }

    let key = table.columns.iter().filter(|column| column.primary_key());
    let key: Vec<_> = key.map(|column| column.name.to_string()).collect();
    if !key.is_empty() {
        // Only a named key is among the constraints.
        let name = table
            .constraints
            .iter()
            .find(|constraint| constraint.kind == SQLConstraintKind::PrimaryKey)
            .and_then(|constraint| constraint.name);
        let mut entity = PrimaryKey::from_strings(
            table.name.to_string(),
            name.map_or_else(|| format!("{}_pk", table.name), ToString::to_string),
            key,
        );
        entity.name_explicit = name.is_some();
        entities.push(SQLiteEntity::PrimaryKey(entity));
    }

    let foreign_keys = table.foreign_keys.iter();
    entities.extend(
        foreign_keys.map(|key| SQLiteEntity::ForeignKey(foreign_key_entity(table.name, key))),
    );
    for constraint in table.constraints {
        entities.extend(constraint_entity(table.name, constraint));
    }
}

fn column_entity(table: &'static str, column: &ColumnRef) -> Column {
    let mut entity = Column::new(table, column.name, column.sql_type);
    entity.not_null = column.not_null();
    if let ColumnDialect::SQLite {
        autoincrement,
        default,
        generated_expression,
        generated_stored,
        collate,
        ..
    } = column.dialect
    {
        entity.autoincrement = autoincrement.then_some(true);
        entity.default = default.map(Cow::Borrowed);
        entity.generated = generated_expression.map(|expression| Generated {
            expression: Cow::Borrowed(expression),
            gen_type: if generated_stored {
                GeneratedType::Stored
            } else {
                GeneratedType::Virtual
            },
        });
        entity.collate = collate.map(Cow::Borrowed);
    }
    entity
}

fn foreign_key_entity(table: &str, key: &ForeignKeyRef) -> ForeignKey {
    let names = |columns: &[&str]| columns.iter().map(ToString::to_string).collect();
    let mut entity = ForeignKey::from_strings(
        table.to_string(),
        key.name.to_string(),
        names(key.source_columns),
        key.target_table.to_string(),
        names(key.target_columns),
    );
    entity.name_explicit = key.name_explicit;
    entity.on_delete = key.on_delete.map(Cow::Borrowed);
    entity.on_update = key.on_update.map(Cow::Borrowed);
    entity.initially_deferred = key.initially_deferred;
    entity
}

/// The entity of a constraint that has no metadata of its own, as columns and
/// foreign keys have.
fn constraint_entity(table: &'static str, constraint: &ConstraintRef) -> Option<SQLiteEntity> {
    let name = constraint.name?;
    match constraint.kind {
        SQLConstraintKind::Unique => {
            let columns = constraint.columns.iter().map(ToString::to_string);
            let mut entity = UniqueConstraint::from_strings(
                table.to_string(),
                name.to_string(),
                columns.collect(),
            );
            entity.name_explicit = constraint.name_explicit;
            Some(SQLiteEntity::UniqueConstraint(entity))
        }
        SQLConstraintKind::Check => {
            let expression = constraint.check_expression?;
            let entity = CheckConstraint::new(table, name, expression);
            Some(SQLiteEntity::CheckConstraint(entity))
        }
        SQLConstraintKind::PrimaryKey | SQLConstraintKind::ForeignKey => None,
    }
}
