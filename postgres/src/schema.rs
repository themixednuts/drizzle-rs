//! The entities of a schema struct, which migrations compare.
//!
//! Public only for code emitted by `drizzle-macros`.

use crate::common::{PostgresIndexInfo, PostgresSchemaType, PostgresViewInfo};
use crate::prelude::*;

use drizzle_core::schema::SQLEnumInfo;
use drizzle_core::{
    ColumnDialect, ColumnRef, ConstraintRef, ForeignKeyRef, SQLConstraintKind, SQLPolicyInfo,
    TableDialect, TableRef,
};
use drizzle_types::postgres::ddl::{
    CheckConstraint, Column, Enum, ForeignKey, Generated, GeneratedType, IdentityDef, Index,
    IndexColumn, Policy, PostgresEntity, PrimaryKey, Schema, Table, UniqueConstraint, View,
    ViewWithOptionDef,
};

const DEFAULT_SCHEMA: &str = "public";

/// The entities the items of a schema make, and the schemas they need.
#[must_use]
pub fn entities(items: &[PostgresSchemaType]) -> Vec<PostgresEntity> {
    let mut schemas: Vec<&'static str> = Vec::new();
    let mut entities = Vec::new();
    for item in items {
        let schema = match item {
            PostgresSchemaType::Table(table) => table.schema,
            PostgresSchemaType::View(view) => view.schema(),
            PostgresSchemaType::Policy(policy) => policy.table().schema,
            PostgresSchemaType::Enum(info) => info.schema(),
            PostgresSchemaType::Index(_) | PostgresSchemaType::Trigger => None,
        };
        if let Some(schema) = schema.filter(|schema| *schema != DEFAULT_SCHEMA)
            && !schemas.contains(&schema)
        {
            schemas.push(schema);
            entities.push(PostgresEntity::Schema(Schema::new(schema)));
        }
        match item {
            PostgresSchemaType::Table(table) => table_entities(table, &mut entities),
            PostgresSchemaType::View(info) => {
                entities.push(PostgresEntity::View(view_entity(*info)));
            }
            PostgresSchemaType::Index(info) => {
                entities.push(PostgresEntity::Index(index_entity(*info)));
            }
            PostgresSchemaType::Policy(info) => {
                entities.push(PostgresEntity::Policy(policy_entity(*info)));
            }
            PostgresSchemaType::Enum(info) => {
                entities.push(PostgresEntity::Enum(enum_entity(*info)));
            }
            PostgresSchemaType::Trigger => {}
        }
    }
    entities
}

/// The `CREATE VIEW` statement of a view whose options or `SELECT` are only
/// known at run time.
#[must_use]
pub fn create_view_sql(info: &dyn PostgresViewInfo) -> String {
    view_entity(info).create_view_sql()
}

fn view_entity(info: &dyn PostgresViewInfo) -> View {
    let mut view = View::new(info.schema().unwrap_or(DEFAULT_SCHEMA), info.name());
    view.definition = Some(info.definition_sql()).filter(|sql| !sql.is_empty());
    view.is_existing = info.is_existing();
    view.materialized = info.is_materialized();
    view.with = info
        .with_options()
        .map(ViewWithOptionDef::into_view_with_option);
    view.with_no_data = info.with_no_data().then_some(true);
    view.using = info.using_clause().map(Cow::Borrowed);
    view.tablespace = info.tablespace().map(Cow::Borrowed);
    view
}

fn index_entity(info: &dyn PostgresIndexInfo) -> Index {
    let table = info.table();
    let columns = info.key_parts().iter().copied().map(IndexColumn::from);
    let mut index = Index::new(
        table.schema.unwrap_or(DEFAULT_SCHEMA),
        table.name,
        info.name(),
        columns.collect(),
    );
    index.is_unique = info.is_unique();
    index.where_clause = info.where_clause().map(Cow::Borrowed);
    index.method = info.method().map(Cow::Borrowed);
    index.concurrently = info.is_concurrent();
    index
}

fn policy_entity(info: &dyn SQLPolicyInfo) -> Policy {
    let table = info.table();
    let mut policy = Policy::new(
        table.schema.unwrap_or(DEFAULT_SCHEMA),
        table.name,
        info.name(),
    );
    policy.as_clause = info.as_clause().map(Cow::Borrowed);
    policy.for_clause = info.for_clause().map(Cow::Borrowed);
    let roles = info.to();
    policy.to = (!roles.is_empty()).then(|| roles.iter().copied().map(Cow::Borrowed).collect());
    policy.using = info.using().map(Cow::Borrowed);
    policy.with_check = info.with_check().map(Cow::Borrowed);
    policy
}

fn enum_entity(info: &dyn SQLEnumInfo) -> Enum {
    Enum::from_strings(
        info.schema().unwrap_or(DEFAULT_SCHEMA).to_string(),
        info.name().to_string(),
        info.variants().iter().map(ToString::to_string).collect(),
    )
}

fn table_entities(table: &TableRef, entities: &mut Vec<PostgresEntity>) {
    let schema = table.schema.unwrap_or(DEFAULT_SCHEMA);
    let mut entity = Table::new(schema, table.name);
    if let TableDialect::PostgreSQL {
        is_unlogged,
        is_temporary,
        inherits,
        tablespace,
        is_rls_enabled,
        comment,
    } = table.dialect
    {
        entity.is_unlogged = is_unlogged.then_some(true);
        entity.is_temporary = is_temporary.then_some(true);
        entity.inherits = inherits.map(Cow::Borrowed);
        entity.tablespace = tablespace.map(Cow::Borrowed);
        entity.is_rls_enabled = is_rls_enabled.then_some(true);
        entity.comment = comment.map(Cow::Borrowed);
    }
    entities.push(PostgresEntity::Table(entity));

    let columns = table.columns.iter();
    entities.extend(
        columns.map(|column| PostgresEntity::Column(column_entity(schema, table.name, column))),
    );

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
            schema.to_string(),
            table.name.to_string(),
            name.map_or_else(|| format!("{}_pkey", table.name), ToString::to_string),
            key,
        );
        entity.name_explicit = name.is_some();
        entities.push(PostgresEntity::PrimaryKey(entity));
    }

    // A unique column and a constraint of the table can be the same one.
    let is_repeated = |name: &str| {
        table
            .constraints
            .iter()
            .any(|other| other.name == Some(name))
    };
    for column in table.columns.iter().filter(|column| column.unique()) {
        let name = format!("{}_{}_key", table.name, column.name);
        if !is_repeated(&name) {
            entities.push(PostgresEntity::UniqueConstraint(
                UniqueConstraint::from_strings(
                    schema.to_string(),
                    table.name.to_string(),
                    name,
                    Vec::from([column.name.to_string()]),
                ),
            ));
        }
    }
    entities.extend(
        table
            .foreign_keys
            .iter()
            .map(|key| PostgresEntity::ForeignKey(foreign_key_entity(schema, table.name, key))),
    );
    for constraint in table.constraints {
        entities.extend(constraint_entity(schema, table.name, constraint));
    }
}

fn column_entity(schema: &'static str, table: &'static str, column: &ColumnRef) -> Column {
    let mut entity = Column::new(schema, table, column.name, column.sql_type);
    entity.not_null = column.not_null();
    if let ColumnDialect::PostgreSQL {
        dimensions,
        identity,
        type_schema,
        default,
        generated_expression,
        generated_stored,
        collate,
        comment,
        ..
    } = column.dialect
    {
        entity.dimensions = dimensions;
        entity.identity = identity.map(IdentityDef::into_identity);
        entity.type_schema = type_schema.map(Cow::Borrowed);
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
        entity.comment = comment.map(Cow::Borrowed);
    }
    entity
}

fn foreign_key_entity(schema: &str, table: &str, key: &ForeignKeyRef) -> ForeignKey {
    let names = |columns: &[&str]| columns.iter().map(ToString::to_string).collect();
    let mut entity = ForeignKey::from_strings(
        schema.to_string(),
        table.to_string(),
        key.name.to_string(),
        names(key.source_columns),
        key.target_schema.to_string(),
        key.target_table.to_string(),
        names(key.target_columns),
    );
    entity.name_explicit = key.name_explicit;
    entity.on_delete = key.on_delete.map(Cow::Borrowed);
    entity.on_update = key.on_update.map(Cow::Borrowed);
    entity.deferrable = key.deferrable;
    entity.initially_deferred = key.initially_deferred;
    entity
}

/// The entity of a constraint that has no metadata of its own, as columns and
/// foreign keys have.
fn constraint_entity(
    schema: &'static str,
    table: &'static str,
    constraint: &ConstraintRef,
) -> Option<PostgresEntity> {
    let name = constraint.name?;
    match constraint.kind {
        SQLConstraintKind::Unique => {
            let columns = constraint.columns.iter().map(ToString::to_string);
            let mut entity = UniqueConstraint::from_strings(
                schema.to_string(),
                table.to_string(),
                name.to_string(),
                columns.collect(),
            );
            entity.name_explicit = constraint.name_explicit;
            entity.nulls_not_distinct = constraint.nulls_not_distinct;
            entity.deferrable = constraint.deferrable;
            entity.initially_deferred = constraint.initially_deferred;
            Some(PostgresEntity::UniqueConstraint(entity))
        }
        SQLConstraintKind::Check => {
            let expression = constraint.check_expression?;
            let entity = CheckConstraint::new(schema, table, name, expression);
            Some(PostgresEntity::CheckConstraint(entity))
        }
        SQLConstraintKind::PrimaryKey | SQLConstraintKind::ForeignKey => None,
    }
}
