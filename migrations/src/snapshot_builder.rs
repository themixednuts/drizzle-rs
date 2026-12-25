//! Builds the snapshot that migrations are diffed with from parsed schema
//! files.
//!
//! The snapshot has the entities that `Schema::to_snapshot()` has when the
//! program runs: the same SQL types, defaults and constraint names. What only
//! the running program knows, such as the type behind a `Drizzle*Column` impl,
//! comes with a warning from the [parser](crate::parser).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use drizzle_types::parens::parenthesize;
use drizzle_types::{Casing, Dialect};
use heck::ToSnakeCase;

use crate::mysql::MySQLSnapshot;
use crate::parser::{
    ForeignKeySpec, ParseResult, ParsedEnum, ParsedField, ParsedIndex, ParsedPolicy, ParsedTable,
    ParsedView, PgEnumStorage, UniqueSpec, split,
};
use crate::postgres::PostgresSnapshot;
use crate::schema::Snapshot;
use crate::sqlite::SQLiteSnapshot;

impl Snapshot {
    /// Builds the snapshot of the items that `dialect` has in the parsed
    /// files, which may declare several dialects' schemas.
    ///
    /// `casing` changes nothing: the macros always name tables and columns in
    /// snake case.
    #[must_use]
    pub fn from_parse_result(
        result: &ParseResult,
        dialect: Dialect,
        casing: Option<Casing>,
    ) -> Self {
        let _ = casing;
        let schema = Schema::new(result, dialect);
        match dialect {
            Dialect::SQLite => Self::Sqlite(sqlite_snapshot(&schema)),
            Dialect::PostgreSQL => Self::Postgres(postgres_snapshot(&schema)),
            Dialect::MySQL => Self::MySQL(mysql_snapshot(&schema)),
        }
    }
}

/// The items of one dialect, in the order of the source.
///
/// A schema struct selects its tables and their indexes. It selects MySQL
/// views too; the other dialects' generated schemas do not list views and
/// enums, so all of those are kept.
struct Schema<'a> {
    result: &'a ParseResult,
    dialect: Dialect,
    members: Option<HashSet<&'a str>>,
    tables: Vec<&'a ParsedTable>,
    by_path: HashMap<&'a str, &'a ParsedTable>,
}

/// A foreign key with the names the database knows.
struct ForeignKey<'a> {
    spec: &'a ForeignKeySpec,
    name: String,
    columns: Vec<String>,
    target: String,
    target_columns: Vec<String>,
}

/// A unique constraint with the names the database knows.
struct Unique<'a> {
    /// The table-level constraint; `None` for a column's.
    spec: Option<&'a UniqueSpec>,
    name: String,
    columns: Vec<String>,
}

impl Unique<'_> {
    fn is_named(&self) -> bool {
        self.spec.is_some_and(|spec| spec.name.is_some())
    }
}

impl<'a> Schema<'a> {
    fn new(result: &'a ParseResult, dialect: Dialect) -> Self {
        let mut schema = Self {
            result,
            dialect,
            members: result.schemas.get(&dialect).map(|schema| {
                let members = schema.member_types.iter();
                members.map(String::as_str).collect()
            }),
            tables: Vec::new(),
            by_path: HashMap::new(),
        };
        let mut tables = in_order(result.tables.values(), |table| table.order);
        tables.retain(|table| table.dialect == dialect && schema.members_have(&table.path));
        schema.by_path = tables
            .iter()
            .map(|table| (table.path.as_str(), *table))
            .collect();
        schema.tables = tables;
        schema
    }

    fn members_have(&self, item: &str) -> bool {
        let members = self.members.as_ref();
        members.is_none_or(|members| members.contains(item))
    }

    /// The indexes of the schema's tables.
    fn indexes(&self) -> Vec<&'a ParsedIndex> {
        let mut indexes = in_order(self.result.indexes.values(), |index| index.order);
        indexes.retain(|index| {
            index.dialect == self.dialect && self.by_path.contains_key(index.spec.table.as_str())
        });
        indexes
    }

    fn views(&self) -> Vec<&'a ParsedView> {
        let mut views = in_order(self.result.views.values(), |view| view.order);
        views.retain(|view| {
            view.dialect == self.dialect
                && (self.dialect != Dialect::MySQL || self.members_have(&view.path))
        });
        views
    }

    /// The enums that are PostgreSQL types of their own, not stored as text
    /// or a number.
    fn native_enums(&self) -> Vec<&'a ParsedEnum> {
        let mut enums = in_order(self.result.enums.values(), |item| item.order);
        enums.retain(|item| item.dialect == self.dialect && item.storage == PgEnumStorage::Native);
        enums
    }

    /// The policies, without those on a table that the schema struct leaves
    /// out.
    fn policies(&self) -> Vec<&'a ParsedPolicy> {
        let mut policies = in_order(self.result.policies.values(), |policy| policy.order);
        policies.retain(|policy| {
            let is_declared = self.result.table(&policy.table, self.dialect).is_some();
            policy.dialect == self.dialect
                && (!is_declared || self.by_path.contains_key(policy.table.as_str()))
        });
        policies
    }

    /// The name in the database of the table at `path`, or of one that is in no
    /// parsed file.
    fn table_name(&self, path: &str) -> String {
        self.by_path.get(path).map_or_else(
            || split(path).1.to_snake_case(),
            |table| table.spec.name.clone(),
        )
    }

    /// The names in the database of the table's `fields`.
    fn column_names<'f>(
        &self,
        path: &str,
        fields: impl IntoIterator<Item = &'f String>,
    ) -> Vec<String> {
        let table = self.by_path.get(path);
        let name = |field: &String| {
            let column = table.and_then(|table| table.field(field));
            column.map_or_else(
                || field.trim_start_matches("r#").to_snake_case(),
                |column| column.spec.name.clone(),
            )
        };
        fields.into_iter().map(name).collect()
    }

    fn postgres_schema(&self, path: &str) -> String {
        let table = self.by_path.get(path);
        let schema = table.and_then(|table| table.spec.schema.clone());
        schema.unwrap_or_else(public)
    }

    fn mysql_database(&self, path: &str) -> Option<Cow<'static, str>> {
        let table = self.by_path.get(path)?;
        table.spec.database.clone().map(Cow::Owned)
    }

    /// The foreign keys of the table's fields, then its own.
    fn foreign_keys(&self, table: &'a ParsedTable) -> Vec<ForeignKey<'a>> {
        let keys = table.foreign_keys();
        keys.clone()
            .map(|spec| {
                let columns = self.column_names(&table.path, &spec.columns);
                let target = self.table_name(&spec.target);
                let target_columns = self.column_names(&spec.target, &spec.target_columns);
                let name = spec.name.clone().unwrap_or_else(|| {
                    if self.dialect == Dialect::SQLite {
                        return format!(
                            "fk_{}_{}_{target}_{}_fk",
                            table.spec.name,
                            columns.join("_"),
                            target_columns.join("_")
                        );
                    }
                    // Another key that starts with the same column takes the
                    // shorter name.
                    let collides = keys.clone().any(|other| {
                        !std::ptr::eq(other, spec) && other.columns.first() == spec.columns.first()
                    });
                    let columns: Vec<_> = columns.iter().map(String::as_str).collect();
                    let columns = drizzle_types::names::composite_foreign_key_name_columns(
                        &columns, collides,
                    );
                    if self.dialect == Dialect::MySQL {
                        drizzle_types::mysql::names::foreign_key_name(&table.spec.name, columns)
                    } else {
                        drizzle_types::postgres::names::foreign_key_name(&table.spec.name, columns)
                    }
                });
                ForeignKey {
                    spec,
                    name,
                    columns,
                    target,
                    target_columns,
                }
            })
            .collect()
    }

    /// The unique constraints of the table's fields, then its own. A
    /// `unique(columns(email), deferrable)` of the table replaces the
    /// constraint of the same name on the field.
    fn uniques(&self, table: &'a ParsedTable) -> Vec<Unique<'a>> {
        let suffix = match self.dialect {
            Dialect::SQLite => "unique",
            Dialect::PostgreSQL | Dialect::MySQL => "key",
        };
        let default_name =
            |columns: &[String]| format!("{}_{}_{suffix}", table.spec.name, columns.join("_"));
        let on_table: Vec<_> = table
            .spec
            .uniques
            .iter()
            .map(|spec| {
                let columns = self.column_names(&table.path, &spec.columns);
                let name = spec.name.clone();
                Unique {
                    spec: Some(spec),
                    name: name.unwrap_or_else(|| default_name(&columns)),
                    columns,
                }
            })
            .collect();
        let mut uniques: Vec<_> = table
            .unique_columns()
            .map(|column| {
                let columns = vec![column.name.clone()];
                Unique {
                    spec: None,
                    name: default_name(&columns),
                    columns,
                }
            })
            .filter(|unique| on_table.iter().all(|other| other.name != unique.name))
            .collect();
        uniques.extend(on_table);
        uniques
    }

    /// The columns of the primary key.
    fn primary_key(&self, table: &ParsedTable) -> Vec<String> {
        let columns = table.fields.iter().map(|field| &field.spec);
        columns
            .filter(|column| column.primary)
            .map(|column| column.name.clone())
            .collect()
    }

    /// The name and the expression of each check, of the fields, then of the
    /// table.
    fn checks(&self, table: &'a ParsedTable) -> Vec<(String, String)> {
        let name = &table.spec.name;
        let on_fields = table.fields.iter().filter_map(|field| {
            let check = field.spec.check.as_deref()?;
            Some((format!("{name}_{}_check", field.spec.name), check))
        });
        let count = table.spec.checks.len();
        let on_table = table.spec.checks.iter().enumerate().map(|(index, check)| {
            let default_name = || match count {
                1 => format!("{name}_check"),
                _ => format!("{name}_check{}", index + 1),
            };
            let name = check.name.clone().unwrap_or_else(default_name);
            (name, check.expr.as_str())
        });
        on_fields
            .chain(on_table)
            .map(|(name, expr)| (name, expr.trim().to_owned()))
            .collect()
    }
}

/// A name in the database, with the schema it is in.
type SQLName = (String, String);

/// An item that takes a name in the database: what it is, its path and the
/// name.
struct Relation<'a> {
    kind: &'static str,
    path: &'a str,
    name: &'a str,
    key: SQLName,
}

impl<'a> Schema<'a> {
    /// The items that share one space of names: tables, views, indexes and the
    /// types of PostgreSQL enums.
    fn relations(&self) -> Vec<Relation<'a>> {
        let relation = |kind, path: &'a str, of: Option<&str>, name: &'a str| {
            let of = of.unwrap_or_default();
            let key = match self.dialect {
                Dialect::SQLite => (String::new(), name.to_ascii_lowercase()),
                Dialect::PostgreSQL if of == "public" => (String::new(), name.to_owned()),
                // MySQL snapshots have one database, so its name says nothing.
                Dialect::MySQL => (String::new(), name.to_owned()),
                Dialect::PostgreSQL => (of.to_owned(), name.to_owned()),
            };
            Relation {
                kind,
                path,
                name,
                key,
            }
        };
        let mut relations = Vec::new();
        for table in &self.tables {
            let of = table.spec.schema.as_deref();
            relations.push(relation("table", &table.path, of, &table.spec.name));
        }
        for view in self.views() {
            relations.push(relation(
                "view",
                &view.path,
                view.schema.as_deref(),
                &view.sql_name,
            ));
        }
        if self.dialect == Dialect::PostgreSQL {
            for item in self.native_enums() {
                relations.push(relation(
                    "enum",
                    &item.path,
                    item.schema.as_deref(),
                    &item.name,
                ));
            }
        }
        // MySQL's index names are the table's.
        if self.dialect != Dialect::MySQL {
            for index in self.indexes() {
                let table = self.by_path.get(index.spec.table.as_str());
                let of = table.and_then(|table| table.spec.schema.as_deref());
                relations.push(relation("index", &index.path, of, &index.spec.name));
            }
        }
        for policy in self.policies() {
            // Its name is its table's.
            let of = format!("policy of {}", policy.table);
            relations.push(Relation {
                kind: "policy",
                path: &policy.path,
                name: &policy.sql_name,
                key: (of, policy.sql_name.clone()),
            });
        }
        relations
    }
}

/// Two items with one name in the database, of which a build has one.
pub(crate) struct Duplicate {
    /// The path of the one the snapshot has.
    pub kept: String,
    pub dropped: String,
}

/// The items of one kind that share a name with another, where either one
/// `is_gated`: it is behind a `#[cfg(...)]` the parser could not decide.
pub(crate) fn gated_duplicates(
    result: &ParseResult,
    dialect: Dialect,
    is_gated: impl Fn(&str) -> bool,
) -> Vec<Duplicate> {
    let schema = Schema::new(result, dialect);
    let mut duplicates = Vec::new();
    let mut taken: HashMap<(&str, SQLName), &str> = HashMap::new();
    for Relation {
        kind, path, key, ..
    } in schema.relations()
    {
        let first = taken.entry((kind, key)).or_insert(path);
        let dropped = match (*first == path, is_gated(first), is_gated(path)) {
            (true, ..) | (_, false, false) => continue,
            (_, true, false) => std::mem::replace(first, path),
            (_, _, true) => path,
        };
        duplicates.push(Duplicate {
            kept: (*first).to_owned(),
            dropped: dropped.to_owned(),
        });
    }
    duplicates
}

/// Why the items cannot be one schema: tables, views and indexes that take
/// the same name, foreign keys to a table that is not always there, or, on
/// MySQL, whatever else its snapshots do not allow.
pub(crate) fn conflicts(result: &ParseResult) -> Vec<String> {
    let dialects = [Dialect::SQLite, Dialect::PostgreSQL, Dialect::MySQL];
    let mut errors = Vec::new();
    for dialect in dialects {
        let schema = Schema::new(result, dialect);
        let mut references = Vec::new();
        let mut taken: HashMap<SQLName, String> = HashMap::new();
        for relation in schema.relations() {
            let Relation {
                kind, path, name, ..
            } = relation;
            let item = format!("{kind} `{path}`");
            if let Some(first) = taken.get(&relation.key) {
                errors.push(format!(
                    "{item} and {first} are both named `{name}` in the database"
                ));
            } else {
                taken.insert(relation.key, item);
            }
        }
        for table in &schema.tables {
            for key in table.foreign_keys() {
                let Some(target) = schema.by_path.get(key.target.as_str()) else {
                    continue;
                };
                let problem = if table.spec.temporary != target.spec.temporary {
                    "only temporary tables can, and must, reference temporary tables"
                } else if target.spec.unlogged && !table.spec.unlogged {
                    "only an `unlogged` table can reference an `unlogged` one"
                } else {
                    continue;
                };
                references.push(format!(
                    "table `{}` references `{}`: {problem}",
                    table.path, target.path
                ));
            }
        }
        if dialect == Dialect::MySQL
            && errors.is_empty()
            && let Err(error) =
                crate::mysql::MySQLDDL::try_from_entities(mysql_snapshot(&schema).ddl)
        {
            errors.push(error.to_string());
        }
        errors.extend(references);
    }
    errors
}

/// The items in the order of the source.
fn in_order<'a, T>(items: impl Iterator<Item = &'a T>, order: impl Fn(&T) -> usize) -> Vec<&'a T> {
    let mut items: Vec<&T> = items.collect();
    items.sort_by_key(|item| order(item));
    items
}

fn owned(value: &Option<String>) -> Option<Cow<'static, str>> {
    value.clone().map(Cow::Owned)
}

fn owned_all(values: Vec<String>) -> Vec<Cow<'static, str>> {
    values.into_iter().map(Cow::Owned).collect()
}

fn public() -> String {
    "public".to_owned()
}

fn sqlite_snapshot(schema: &Schema<'_>) -> SQLiteSnapshot {
    use crate::sqlite::{
        CheckConstraint, Column, ForeignKey, Generated, GeneratedType, Index, IndexColumn,
        IndexOrigin, PrimaryKey, SqliteEntity, Table, UniqueConstraint, View,
    };

    let mut snapshot = SQLiteSnapshot::new();
    for table in &schema.tables {
        let spec = &table.spec;
        let name = || spec.name.clone();
        let mut entity = Table::new(name());
        entity.strict = spec.strict;
        entity.without_rowid = spec.without_rowid;
        snapshot.add_entity(SqliteEntity::Table(entity));

        for field in &table.fields {
            let spec = &field.spec;
            let sql_type = spec.sql_type.clone().unwrap_or_default();
            let mut column = Column::new(name(), spec.name.clone(), sql_type);
            column.not_null = !spec.nullable;
            if spec.autoincrement {
                column = column.autoincrement();
            }
            column.default = owned(&spec.default);
            column.generated = spec.generated.as_ref().map(|generated| Generated {
                expression: parenthesize(Dialect::SQLite, &generated.expression)
                    .into_owned()
                    .into(),
                gen_type: if generated.stored {
                    GeneratedType::Stored
                } else {
                    GeneratedType::Virtual
                },
            });
            column.collate = owned(&spec.collate);
            snapshot.add_entity(SqliteEntity::Column(column));
        }

        let primary_key = schema.primary_key(table);
        if !primary_key.is_empty() {
            let key_name = spec.primary_key_name.clone();
            let is_named = key_name.is_some();
            let key_name = key_name.unwrap_or_else(|| format!("{}_pk", spec.name));
            let mut key = PrimaryKey::from_strings(name(), key_name, primary_key);
            key.name_explicit = is_named;
            snapshot.add_entity(SqliteEntity::PrimaryKey(key));
        }
        for unique in schema.uniques(table) {
            let is_named = unique.is_named();
            let mut entity = UniqueConstraint::from_strings(name(), unique.name, unique.columns);
            entity.name_explicit = is_named;
            snapshot.add_entity(SqliteEntity::UniqueConstraint(entity));
        }
        for (check, expr) in schema.checks(table) {
            let check = CheckConstraint::new(name(), check, expr);
            snapshot.add_entity(SqliteEntity::CheckConstraint(check));
        }
        for key in schema.foreign_keys(table) {
            let mut entity = ForeignKey::from_strings(
                name(),
                key.name,
                key.columns,
                key.target,
                key.target_columns,
            );
            entity.name_explicit = key.spec.name.is_some();
            entity.on_delete = key.spec.on_delete.map(Cow::Borrowed);
            entity.on_update = key.spec.on_update.map(Cow::Borrowed);
            snapshot.add_entity(SqliteEntity::ForeignKey(entity));
        }
    }

    for index in schema.indexes() {
        let spec = &index.spec;
        let columns = spec.columns.iter().map(|column| &column.column);
        let columns = schema.column_names(&spec.table, columns);
        snapshot.add_entity(SqliteEntity::Index(Index {
            table: schema.table_name(&spec.table).into(),
            name: spec.name.clone().into(),
            columns: columns.into_iter().map(IndexColumn::new).collect(),
            is_unique: spec.unique,
            where_clause: owned(&spec.where_clause),
            origin: IndexOrigin::Manual,
        }));
    }

    for view in schema.views() {
        let mut entity = View::new(view.sql_name.clone());
        entity.definition = owned(&view.definition);
        entity.is_existing = view.existing || view.has_opaque_definition;
        snapshot.add_entity(SqliteEntity::View(entity));
    }
    snapshot
}

fn postgres_snapshot(schema: &Schema<'_>) -> PostgresSnapshot {
    use crate::postgres::{
        CheckConstraint, Enum, ForeignKey, Index, IndexColumn, Policy, PostgresEntity, PrimaryKey,
        Schema as DatabaseSchema, Table, UniqueConstraint, View,
    };

    let mut snapshot = PostgresSnapshot::new();
    let enums = schema.native_enums();
    let views = schema.views();

    // Every database has the schema `public`.
    let mut created = HashSet::from([public()]);
    let schemas = schema
        .tables
        .iter()
        .map(|table| table.spec.schema.as_ref())
        .chain(enums.iter().map(|item| item.schema.as_ref()))
        .chain(views.iter().map(|view| view.schema.as_ref()));
    for name in schemas.flatten() {
        if created.insert(name.clone()) {
            let entity = DatabaseSchema::new(name.clone());
            snapshot.add_entity(PostgresEntity::Schema(entity));
        }
    }

    for table in &schema.tables {
        let spec = &table.spec;
        let schema_name = || schema.postgres_schema(&table.path);
        let name = || spec.name.clone();

        let mut entity = Table::new(schema_name(), name());
        // A temporary table is not written to the log either way.
        if spec.temporary {
            entity = entity.temporary();
        } else if spec.unlogged {
            entity = entity.unlogged();
        }
        if spec.rls {
            entity = entity.rls_enabled();
        }
        entity.inherits = owned(&spec.inherits);
        entity.tablespace = owned(&spec.tablespace);
        entity.comment = owned(&spec.comment);
        snapshot.add_entity(PostgresEntity::Table(entity));

        for field in &table.fields {
            let column = postgres_column(schema, table, field);
            snapshot.add_entity(PostgresEntity::Column(column));
        }

        let primary_key = schema.primary_key(table);
        if !primary_key.is_empty() {
            let key_name = spec.primary_key_name.clone();
            let is_named = key_name.is_some();
            let key_name = key_name.unwrap_or_else(|| format!("{}_pkey", spec.name));
            let mut key = PrimaryKey::from_strings(schema_name(), name(), key_name, primary_key);
            key.name_explicit = is_named;
            snapshot.add_entity(PostgresEntity::PrimaryKey(key));
        }
        for unique in schema.uniques(table) {
            let is_named = unique.is_named();
            let mut entity =
                UniqueConstraint::from_strings(schema_name(), name(), unique.name, unique.columns);
            entity.name_explicit = is_named;
            if let Some(spec) = unique.spec {
                entity.nulls_not_distinct = spec.nulls_not_distinct;
                entity.deferrable = spec.deferrable;
                entity.initially_deferred = spec.initially_deferred;
            }
            snapshot.add_entity(PostgresEntity::UniqueConstraint(entity));
        }
        for (check, expr) in schema.checks(table) {
            let check = CheckConstraint::new(schema_name(), name(), check, expr);
            snapshot.add_entity(PostgresEntity::CheckConstraint(check));
        }
        for key in schema.foreign_keys(table) {
            let mut entity = ForeignKey::from_strings(
                schema_name(),
                name(),
                key.name,
                key.columns,
                schema.postgres_schema(&key.spec.target),
                key.target,
                key.target_columns,
            );
            entity.name_explicit = key.spec.name.is_some();
            entity.on_delete = key.spec.on_delete.map(Cow::Borrowed);
            entity.on_update = key.spec.on_update.map(Cow::Borrowed);
            entity.deferrable = key.spec.deferrable;
            entity.initially_deferred = key.spec.initially_deferred;
            snapshot.add_entity(PostgresEntity::ForeignKey(entity));
        }
    }

    for index in schema.indexes() {
        let spec = &index.spec;
        let columns = spec.columns.iter().map(|column| &column.column);
        let columns = schema.column_names(&spec.table, columns);
        snapshot.add_entity(PostgresEntity::Index(Index {
            schema: schema.postgres_schema(&spec.table).into(),
            table: schema.table_name(&spec.table).into(),
            name: spec.name.clone().into(),
            name_explicit: false,
            columns: columns.into_iter().map(IndexColumn::new).collect(),
            is_unique: spec.unique,
            where_clause: owned(&spec.where_clause),
            method: owned(&spec.method),
            with: None,
            concurrently: spec.concurrent,
        }));
    }

    for item in enums {
        let schema_name = item.schema.clone().unwrap_or_else(public);
        let entity = Enum::from_strings(schema_name, item.name.clone(), item.variants.clone());
        snapshot.add_entity(PostgresEntity::Enum(entity));
    }

    for view in views {
        let schema_name = view.schema.clone().unwrap_or_else(public);
        let mut entity = View::new(schema_name, view.sql_name.clone());
        entity.definition = owned(&view.definition);
        entity.materialized = view.materialized;
        entity.is_existing = view.existing || view.has_opaque_definition;
        entity.with_no_data = view.with_no_data.then_some(true);
        entity.using = owned(&view.using);
        entity.tablespace = owned(&view.tablespace);
        snapshot.add_entity(PostgresEntity::View(entity));
    }

    for policy in schema.policies() {
        let mut entity = Policy::new(
            schema.postgres_schema(&policy.table),
            schema.table_name(&policy.table),
            policy.sql_name.clone(),
        );
        entity.as_clause = policy.as_clause.map(Cow::Borrowed);
        entity.for_clause = policy.for_clause.map(Cow::Borrowed);
        entity.to = (!policy.to.is_empty()).then(|| owned_all(policy.to.clone()));
        entity.using = owned(&policy.using);
        entity.with_check = owned(&policy.with_check);
        snapshot.add_entity(PostgresEntity::Policy(entity));
    }
    snapshot
}

fn postgres_column(
    schema: &Schema<'_>,
    table: &ParsedTable,
    field: &ParsedField,
) -> crate::postgres::Column {
    use crate::postgres::ddl::{GeneratedType, IdentityType};
    use crate::postgres::{Column, Generated, Identity};

    let spec = &field.spec;
    let schema_name = schema.postgres_schema(&table.path);
    let identity = spec.identity.as_ref().map(|identity| Identity {
        name: format!("{}_{}_seq", table.spec.name, spec.name).into(),
        schema: Some(schema_name.clone().into()),
        type_: if identity.by_default {
            IdentityType::ByDefault
        } else {
            IdentityType::Always
        },
        increment: owned(&identity.increment),
        min_value: owned(&identity.min_value),
        max_value: owned(&identity.max_value),
        start_with: owned(&identity.start),
        cache: identity.cache,
        cycle: identity.cycle.then_some(true),
    });
    let generated = spec.generated.as_ref().map(|generated| Generated {
        expression: generated.expression.clone().into(),
        gen_type: if generated.stored {
            GeneratedType::Stored
        } else {
            GeneratedType::Virtual
        },
    });
    Column {
        schema: schema_name.into(),
        table: table.spec.name.clone().into(),
        name: spec.name.clone().into(),
        sql_type: spec.sql_type.clone().unwrap_or_default().into(),
        type_schema: owned(&spec.type_schema),
        not_null: !spec.nullable,
        default: owned(&spec.default),
        generated,
        identity,
        dimensions: spec.is_array.then_some(1),
        comment: owned(&spec.comment),
        collate: owned(&spec.collate),
        ordinal_position: None,
    }
}

fn mysql_snapshot(schema: &Schema<'_>) -> MySQLSnapshot {
    use crate::mysql::{
        CheckConstraint, Column, ForeignKey, Generated, GeneratedType, Index, IndexColumn,
        MySQLDDL, MySQLEntity, PrimaryKey, ReferentialAction, Table, UniqueConstraint, View,
    };

    let mut snapshot = MySQLSnapshot::new();
    for table in &schema.tables {
        let spec = &table.spec;
        let database = || owned(&spec.database);
        let name = || Cow::Owned(spec.name.clone());

        let mut entity = Table::new(name());
        entity.database = database();
        entity.temporary = spec.temporary;
        entity.engine = owned(&spec.engine);
        entity.charset = owned(&spec.charset);
        entity.collation = owned(&spec.collate);
        entity.comment = owned(&spec.comment);
        snapshot.add_entity(MySQLEntity::Table(entity));

        let unique_columns: Vec<_> = table.unique_columns().map(|column| &column.name).collect();
        for field in &table.fields {
            let spec = &field.spec;
            let sql_type = spec.sql_type.clone().unwrap_or_default();
            let default = spec.default.as_deref().map(|default| {
                Cow::Owned(drizzle_types::mysql::canonical_default(&sql_type, default))
            });
            let mut column = Column::new(name(), spec.name.clone(), sql_type);
            column.database = database();
            column.not_null = !spec.nullable;
            column.autoincrement = spec.autoincrement;
            column.primary_key = spec.primary;
            column.unique = unique_columns.contains(&&spec.name);
            column.default = default;
            column.on_update = owned(&spec.mysql_on_update);
            column.generated = spec.generated.as_ref().map(|generated| Generated {
                expression: generated.expression.clone().into(),
                generation_type: if generated.stored {
                    GeneratedType::Stored
                } else {
                    GeneratedType::Virtual
                },
            });
            column.inline_type = spec.mysql_values.clone();
            column.charset = owned(&spec.charset);
            column.collation = owned(&spec.collate);
            column.comment = owned(&spec.comment);
            snapshot.add_entity(MySQLEntity::Column(column));
        }

        let primary_key = schema.primary_key(table);
        if !primary_key.is_empty() {
            snapshot.add_entity(MySQLEntity::PrimaryKey(PrimaryKey {
                database: database(),
                table: name(),
                name: None,
                columns: owned_all(primary_key),
            }));
        }
        // A column's own `UNIQUE` is part of the column.
        let uniques = schema.uniques(table).into_iter();
        for unique in uniques.filter(|unique| unique.spec.is_some()) {
            snapshot.add_entity(MySQLEntity::UniqueConstraint(UniqueConstraint {
                database: database(),
                table: name(),
                name: unique.name.into(),
                columns: owned_all(unique.columns),
            }));
        }
        for (check, expr) in schema.checks(table) {
            snapshot.add_entity(MySQLEntity::CheckConstraint(CheckConstraint {
                database: database(),
                table: name(),
                name: check.into(),
                expression: expr.into(),
                enforced: None,
            }));
        }
        for key in schema.foreign_keys(table) {
            snapshot.add_entity(MySQLEntity::ForeignKey(ForeignKey {
                database: database(),
                table: name(),
                name: key.name.into(),
                columns: owned_all(key.columns),
                foreign_database: schema.mysql_database(&key.spec.target),
                foreign_table: key.target.into(),
                foreign_columns: owned_all(key.target_columns),
                on_delete: key.spec.on_delete.and_then(ReferentialAction::from_sql),
                on_update: key.spec.on_update.and_then(ReferentialAction::from_sql),
            }));
        }
    }

    for index in schema.indexes() {
        let spec = &index.spec;
        let names = spec.columns.iter().map(|column| &column.column);
        let names = schema.column_names(&spec.table, names);
        let columns = spec.columns.iter().zip(names).map(|(column, name)| {
            let options = &column.mysql;
            let mut column = match &options.expression {
                Some(expression) => IndexColumn::expression(expression.clone()),
                None => IndexColumn::column(name),
            };
            column.length = options.prefix;
            column.ascending = options.ascending;
            column
        });
        snapshot.add_entity(MySQLEntity::Index(Index {
            database: schema.mysql_database(&spec.table),
            table: schema.table_name(&spec.table).into(),
            name: spec.name.clone().into(),
            columns: columns.collect(),
            unique: spec.unique,
            using: spec.mysql_using,
            algorithm: spec.mysql_algorithm,
            lock: spec.mysql_lock,
            comment: None,
            visible: None,
        }));
    }

    for view in schema.views() {
        let mut entity = View::new(
            view.sql_name.clone(),
            view.definition.clone().unwrap_or_default(),
        );
        entity.database = owned(&view.database);
        entity.definition = owned(&view.definition);
        entity.algorithm = view.mysql_algorithm;
        entity.sql_security = view.mysql_sql_security;
        entity.check_option = view.mysql_check_option;
        entity.is_existing = view.existing || view.has_opaque_definition;
        snapshot.add_entity(MySQLEntity::View(entity));
    }

    // The parser reports entities that make no valid schema.
    if let Ok(ddl) = MySQLDDL::try_from_entities(snapshot.ddl.clone()) {
        snapshot.ddl = ddl.to_entities();
    }
    snapshot
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::SchemaParser;

    fn sqlite_snapshot(code: &str) -> SQLiteSnapshot {
        let result = SchemaParser::parse(code);
        assert!(
            result.errors.is_empty(),
            "parse errors: {:?}",
            result.errors
        );
        match Snapshot::from_parse_result(&result, Dialect::SQLite, None) {
            Snapshot::Sqlite(s) => s,
            Snapshot::Postgres(_) | Snapshot::MySQL(_) => panic!("expected SQLite snapshot"),
        }
    }

    fn postgres_snapshot(code: &str) -> PostgresSnapshot {
        let result = SchemaParser::parse(code);
        assert!(
            result.errors.is_empty(),
            "parse errors: {:?}",
            result.errors
        );
        match Snapshot::from_parse_result(&result, Dialect::PostgreSQL, None) {
            Snapshot::Postgres(s) => s,
            Snapshot::Sqlite(_) | Snapshot::MySQL(_) => panic!("expected Postgres snapshot"),
        }
    }

    fn mysql_snapshot(code: &str) -> MySQLSnapshot {
        let result = SchemaParser::parse(code);
        assert!(
            result.errors.is_empty(),
            "parse errors: {:?}",
            result.errors
        );
        match Snapshot::from_parse_result(&result, Dialect::MySQL, None) {
            Snapshot::MySQL(snapshot) => snapshot,
            Snapshot::Sqlite(_) | Snapshot::Postgres(_) => panic!("expected MySQL snapshot"),
        }
    }

    #[test]
    fn opaque_query_views_are_unmanaged_for_every_dialect() {
        let sqlite = sqlite_snapshot(
            r#"
#[SQLiteView(query(select(Users::id), from(Users)))]
pub struct UserIds { pub id: i64 }
"#,
        );
        let sqlite_view = sqlite
            .ddl
            .iter()
            .find_map(|entity| match entity {
                crate::sqlite::SqliteEntity::View(view) => Some(view),
                _ => None,
            })
            .expect("SQLite query view");
        assert!(sqlite_view.is_existing);
        assert!(sqlite_view.definition.is_none());

        let postgres = postgres_snapshot(
            r#"
#[PostgresView(query(select(Users::id), from(Users)))]
pub struct UserIds { pub id: i64 }
"#,
        );
        let postgres_view = postgres
            .ddl
            .iter()
            .find_map(|entity| match entity {
                crate::postgres::PostgresEntity::View(view) => Some(view),
                _ => None,
            })
            .expect("PostgreSQL query view");
        assert!(postgres_view.is_existing);
        assert!(postgres_view.definition.is_none());

        let mysql = mysql_snapshot(
            r#"
#[MySQLView(query(select(Users::id), from(Users)))]
pub struct UserIds { pub id: i64 }
"#,
        );
        let mysql_view = mysql
            .ddl
            .iter()
            .find_map(|entity| match entity {
                crate::mysql::MySQLEntity::View(view) => Some(view),
                _ => None,
            })
            .expect("MySQL query view");
        assert!(mysql_view.is_existing);
        assert!(mysql_view.definition.is_none());
    }

    #[test]
    fn test_mysql_snapshot_preserves_structured_schema_metadata() {
        use crate::mysql::{
            GeneratedType, IndexAlgorithm, IndexLock, IndexMethod, InlineType, MySQLEntity,
            ReferentialAction, ViewAlgorithm, ViewCheckOption, ViewSqlSecurity,
        };

        let snapshot = mysql_snapshot(
            r#"
#[derive(MySQLEnum)]
pub enum AccountKind {
    Person,
    Service,
}

#[MySQLTable(DATABASE = "app", NAME = "tenants", ENGINE = "InnoDB")]
pub struct Tenants {
    #[column(PRIMARY, AUTO_INCREMENT)]
    pub id: u64,
}

#[MySQLTable(
    DATABASE = "app",
    NAME = "account_records",
    ENGINE = "InnoDB",
    DEFAULT_CHARSET = "utf8mb4",
    COLLATE = "utf8mb4_0900_ai_ci",
    COMMENT = "account data",
    UNIQUE(columns(kind, roles), name = "account_kind_roles_key"),
    CHECK(expr = "login_count >= 0")
)]
pub struct AccountRecords {
    #[column(PRIMARY, AUTO_INCREMENT)]
    pub id: u64,
    #[column(REFERENCES = Tenants::id, ON_DELETE = CASCADE, ON_UPDATE = RESTRICT)]
    pub tenant_id: u64,
    #[column(ENUM, CHARSET = "utf8mb4", COLLATE = "utf8mb4_bin", COMMENT = "kind label")]
    pub kind: AccountKind,
    #[column(SET("reader", "writer"))]
    pub roles: String,
    #[column(DEFAULT = 0)]
    pub login_count: u32,
    #[column(TIMESTAMP, DEFAULT = CURRENT_TIMESTAMP, ON_UPDATE = "CURRENT_TIMESTAMP")]
    pub updated_at: String,
    #[column(generated(STORED, "CHAR_LENGTH(roles)"))]
    pub roles_length: u32,
}

#[MySQLTable(DATABASE = "app", NAME = "account_imports", TEMPORARY)]
pub struct AccountImports {
    #[column(PRIMARY)]
    pub id: u64,
}

#[MySQLIndex(unique, using = "hash", algorithm = "inplace", lock = "none")]
pub struct AccountKindIndex(AccountRecords::kind);

#[MySQLView(
    DATABASE = "app",
    NAME = "active_accounts",
    DEFINITION = "SELECT id FROM account_records WHERE login_count > 0",
    ALGORITHM = "MERGE",
    SQL_SECURITY = "INVOKER",
    CHECK_OPTION = "CASCADED"
)]
pub struct ActiveAccounts {
    pub id: u64,
}
"#,
        );

        let table = snapshot
            .ddl
            .iter()
            .find_map(|entity| match entity {
                MySQLEntity::Table(table) if table.name.as_ref() == "account_records" => {
                    Some(table)
                }
                _ => None,
            })
            .expect("account_records table");
        assert_eq!(table.database.as_deref(), Some("app"));
        assert!(!table.temporary);
        assert!(snapshot.ddl.iter().any(|entity| matches!(
            entity,
            MySQLEntity::Table(table) if table.name.as_ref() == "account_imports" && table.temporary
        )));
        assert_eq!(table.engine.as_deref(), Some("InnoDB"));
        assert_eq!(table.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(table.collation.as_deref(), Some("utf8mb4_0900_ai_ci"));
        assert_eq!(table.comment.as_deref(), Some("account data"));

        let column = |name: &str| {
            snapshot
                .ddl
                .iter()
                .find_map(|entity| match entity {
                    MySQLEntity::Column(column) if column.name.as_ref() == name => Some(column),
                    _ => None,
                })
                .expect("column")
        };
        let kind = column("kind");
        assert_eq!(kind.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(kind.collation.as_deref(), Some("utf8mb4_bin"));
        assert_eq!(kind.comment.as_deref(), Some("kind label"));
        assert!(matches!(
            kind.inline_type.as_ref(),
            Some(InlineType::Enum(values))
                if values.values.iter().map(std::convert::AsRef::as_ref).collect::<Vec<_>>()
                    == ["Person", "Service"]
        ));
        assert!(matches!(
            column("roles").inline_type.as_ref(),
            Some(InlineType::Set(values))
                if values.values.iter().map(std::convert::AsRef::as_ref).collect::<Vec<_>>()
                    == ["reader", "writer"]
        ));
        assert_eq!(
            column("updated_at").default.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert_eq!(
            column("updated_at").on_update.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        let generated = column("roles_length")
            .generated
            .as_ref()
            .expect("generated");
        assert_eq!(generated.expression.as_ref(), "CHAR_LENGTH(roles)");
        assert_eq!(generated.generation_type, GeneratedType::Stored);

        let foreign_key = snapshot
            .ddl
            .iter()
            .find_map(|entity| match entity {
                MySQLEntity::ForeignKey(foreign_key) => Some(foreign_key),
                _ => None,
            })
            .expect("foreign key");
        assert_eq!(foreign_key.database.as_deref(), Some("app"));
        assert_eq!(foreign_key.foreign_database.as_deref(), Some("app"));
        assert_eq!(foreign_key.name.as_ref(), "account_records_tenant_id_fkey");
        assert_eq!(foreign_key.on_delete, Some(ReferentialAction::Cascade));
        assert_eq!(foreign_key.on_update, Some(ReferentialAction::Restrict));

        let index = snapshot
            .ddl
            .iter()
            .find_map(|entity| match entity {
                MySQLEntity::Index(index) => Some(index),
                _ => None,
            })
            .expect("index");
        assert_eq!(index.name.as_ref(), "account_kind_index");
        assert!(index.unique);
        assert_eq!(index.using, Some(IndexMethod::Hash));
        assert_eq!(index.algorithm, Some(IndexAlgorithm::Inplace));
        assert_eq!(index.lock, Some(IndexLock::None));

        let view = snapshot
            .ddl
            .iter()
            .find_map(|entity| match entity {
                MySQLEntity::View(view) => Some(view),
                _ => None,
            })
            .expect("view");
        assert_eq!(view.database.as_deref(), Some("app"));
        assert_eq!(view.name.as_ref(), "active_accounts");
        assert_eq!(
            view.definition.as_deref(),
            Some("SELECT id FROM account_records WHERE login_count > 0")
        );
        assert_eq!(view.algorithm, Some(ViewAlgorithm::Merge));
        assert_eq!(view.definer, None);
        assert_eq!(view.sql_security, Some(ViewSqlSecurity::Invoker));
        assert_eq!(view.check_option, Some(ViewCheckOption::Cascaded));
        assert_eq!(view.charset, None);
        assert_eq!(view.collation, None);
        assert!(!view.is_existing);

        // Snapshot serialization is normalized through MySQLDDL rather than
        // depending on source-item order: tables, columns, keys/indexes,
        // foreign keys, then checks are always emitted in category order.
        let category = |entity: &MySQLEntity| match entity {
            MySQLEntity::Table(_) => 0,
            MySQLEntity::Column(_) => 1,
            MySQLEntity::PrimaryKey(_) => 2,
            MySQLEntity::UniqueConstraint(_) => 3,
            MySQLEntity::Index(_) => 4,
            MySQLEntity::ForeignKey(_) => 5,
            MySQLEntity::CheckConstraint(_) => 6,
            MySQLEntity::View(_) => 7,
        };
        assert!(
            snapshot
                .ddl
                .windows(2)
                .all(|pair| category(&pair[0]) <= category(&pair[1])),
            "MySQL snapshot entities must use canonical category order"
        );
    }

    #[test]
    fn test_postgres_snapshot_preserves_column_markers() {
        use crate::postgres::ddl::{GeneratedType, IdentityType, PostgresEntity};

        let code = r#"
#[PostgresTable(schema = "app")]
pub struct PgMarkers {
    #[column(serial, primary)]
    pub id: i32,
    #[column(smallserial)]
    pub small_id: i16,
    #[column(bigserial)]
    pub big_id: i64,
    #[column(json)]
    pub json_doc: AppDoc,
    #[column(jsonb)]
    pub jsonb_doc: AppDoc,
    #[column(identity(by_default))]
    pub identity_id: i32,
    #[column(generated(stored, "first_name || ' ' || last_name"))]
    pub full_name: String,
    #[column(collate = "C")]
    pub sortable: String,
}
"#;

        let snap = postgres_snapshot(code);
        let column = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|entity| {
                    if let PostgresEntity::Column(column) = entity
                        && column.name.as_ref() == name
                    {
                        Some(column)
                    } else {
                        None
                    }
                })
                .expect("expected column")
        };

        // SQL types use the macro's spelling (uppercase `to_sql_type`).
        assert_eq!(column("id").sql_type.as_ref(), "SERIAL");
        assert!(column("id").identity.is_none());
        assert!(column("id").default.is_none());
        assert_eq!(column("small_id").sql_type.as_ref(), "SMALLSERIAL");
        assert_eq!(column("big_id").sql_type.as_ref(), "BIGSERIAL");
        assert_eq!(column("json_doc").sql_type.as_ref(), "JSON");
        assert_eq!(column("jsonb_doc").sql_type.as_ref(), "JSONB");

        let identity = column("identity_id")
            .identity
            .as_ref()
            .expect("expected identity");
        assert_eq!(identity.type_, IdentityType::ByDefault);
        assert_eq!(identity.name.as_ref(), "pg_markers_identity_id_seq");
        assert_eq!(identity.schema.as_deref(), Some("app"));

        let generated = column("full_name")
            .generated
            .as_ref()
            .expect("expected generated column");
        assert_eq!(generated.gen_type, GeneratedType::Stored);
        assert_eq!(
            generated.expression.as_ref(),
            "first_name || ' ' || last_name"
        );
        assert!(column("full_name").identity.is_none());
        assert!(column("full_name").default.is_none());

        assert_eq!(column("sortable").collate.as_deref(), Some("C"));
    }

    #[test]
    fn test_sqlite_uuid_snapshot_storage_respects_column_type() {
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct UuidStorage {
    #[column(primary)]
    pub id: i64,
    pub blob_uuid: uuid::Uuid,
    #[column(text)]
    pub text_uuid: uuid::Uuid,
}
"#;

        let snap = sqlite_snapshot(code);
        let column_type = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|entity| {
                    if let SqliteEntity::Column(column) = entity
                        && column.name.as_ref() == name
                    {
                        Some(column.sql_type.as_ref())
                    } else {
                        None
                    }
                })
                .expect("expected column")
        };

        assert_eq!(column_type("blob_uuid"), "BLOB");
        assert_eq!(column_type("text_uuid"), "TEXT");
    }

    #[test]
    fn test_sqlite_snapshot_preserves_partial_index_predicate() {
        use crate::sqlite::SqliteEntity;

        let snap = sqlite_snapshot(
            r#"
#[SQLiteTable]
pub struct Jobs {
    #[column(primary)]
    pub id: i64,
    pub builder: Option<String>,
}

#[SQLiteIndex(unique, where = "builder IS NULL")]
pub struct IdxPlanJobs(Jobs::id);
"#,
        );

        let index = snap
            .ddl
            .iter()
            .find_map(|entity| match entity {
                SqliteEntity::Index(index) => Some(index),
                _ => None,
            })
            .expect("expected partial index");
        assert!(index.is_unique);
        assert_eq!(index.where_clause.as_deref(), Some("builder IS NULL"));
    }

    #[test]
    fn test_sqlite_string_defaults_are_sql_quoted() {
        // P4: string defaults become SQL-quoted with '' doubling, matching
        // the macro's rendering; SQL expressions pass through with the
        // macro's normalization.
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Defaults {
    #[column(default = "hello")]
    pub greeting: String,
    #[column(default = "it's")]
    pub quoted: String,
    #[column(default = CURRENT_TIMESTAMP)]
    pub created_at: String,
    #[column(default = strftime("%s", "now"))]
    pub epoch: i64,
    #[column(default = true)]
    pub active: bool,
}
"#;

        let snap = sqlite_snapshot(code);
        let default_of = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|entity| {
                    if let SqliteEntity::Column(column) = entity
                        && column.name.as_ref() == name
                    {
                        Some(column.default.as_deref().map(str::to_string))
                    } else {
                        None
                    }
                })
                .expect("expected column")
        };

        assert_eq!(default_of("greeting").as_deref(), Some("'hello'"));
        assert_eq!(default_of("quoted").as_deref(), Some("'it''s'"));
        assert_eq!(
            default_of("created_at").as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert_eq!(
            default_of("epoch").as_deref(),
            Some("(strftime('%s', 'now'))")
        );
        assert_eq!(default_of("active").as_deref(), Some("1"));
    }

    #[test]
    fn test_sqlite_fk_actions_are_normalized_and_names_canonical() {
        // P3: SET_NULL renders as `SET NULL`; P14: canonical `fk_..._fk` /
        // `{table}_pk` names.
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Users {
    #[column(primary)]
    pub id: i64,
}

#[SQLiteTable]
pub struct Posts {
    #[column(primary)]
    pub id: i64,
    #[column(references = Users::id, on_delete = SET_NULL, on_update = Cascade)]
    pub author_id: Option<i64>,
}
"#;

        let snap = sqlite_snapshot(code);
        let fk = snap
            .ddl
            .iter()
            .find_map(|e| {
                if let SqliteEntity::ForeignKey(fk) = e {
                    Some(fk)
                } else {
                    None
                }
            })
            .expect("expected foreign key");
        assert_eq!(fk.name.as_ref(), "fk_posts_author_id_users_id_fk");
        assert_eq!(fk.on_delete.as_deref(), Some("SET NULL"));
        assert_eq!(fk.on_update.as_deref(), Some("CASCADE"));

        let pk_names: Vec<&str> = snap
            .ddl
            .iter()
            .filter_map(|e| {
                if let SqliteEntity::PrimaryKey(pk) = e {
                    Some(pk.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(pk_names.contains(&"users_pk"));
        assert!(pk_names.contains(&"posts_pk"));
    }

    #[test]
    fn test_sqlite_generated_collate_check_table_constraints() {
        // P10 + P8: generated/collate/check plus table-level
        // FOREIGN_KEY/UNIQUE/CHECK all survive into the snapshot.
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Parent {
    #[column(primary)]
    pub id_a: i64,
    #[column(primary)]
    pub id_b: i64,
}

#[SQLiteTable(
    FOREIGN_KEY(columns(pa, pb), references(Parent, id_a, id_b), on_delete = "CASCADE"),
    UNIQUE(columns(first, last), name = "people_name_unique"),
    CHECK(expr = "score >= 0")
)]
pub struct People {
    #[column(primary)]
    pub id: i64,
    pub pa: i64,
    pub pb: i64,
    pub first: String,
    #[column(collate = NOCASE)]
    pub last: String,
    #[column(check = "score <= 100")]
    pub score: i64,
    #[column(generated(stored, "first || ' ' || last"))]
    pub full_name: String,
    #[column(generated(virtual, "score * 2"))]
    pub double_score: i64,
}
"#;

        let snap = sqlite_snapshot(code);

        // Composite PK keeps declaration order in one entity.
        let parent_pk = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                SqliteEntity::PrimaryKey(pk) if pk.table.as_ref() == "parent" => Some(pk),
                _ => None,
            })
            .expect("parent pk");
        assert_eq!(parent_pk.name.as_ref(), "parent_pk");
        assert_eq!(
            parent_pk
                .columns
                .iter()
                .map(std::convert::AsRef::as_ref)
                .collect::<Vec<_>>(),
            vec!["id_a", "id_b"]
        );

        let fk = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                SqliteEntity::ForeignKey(fk) => Some(fk),
                _ => None,
            })
            .expect("composite fk");
        assert_eq!(fk.name.as_ref(), "fk_people_pa_pb_parent_id_a_id_b_fk");
        assert_eq!(fk.on_delete.as_deref(), Some("CASCADE"));

        let unique = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                SqliteEntity::UniqueConstraint(u) => Some(u),
                _ => None,
            })
            .expect("table unique");
        assert_eq!(unique.name.as_ref(), "people_name_unique");
        assert!(unique.name_explicit);

        let checks: Vec<&crate::sqlite::CheckConstraint> = snap
            .ddl
            .iter()
            .filter_map(|e| match e {
                SqliteEntity::CheckConstraint(c) => Some(c),
                _ => None,
            })
            .collect();
        assert!(
            checks
                .iter()
                .any(|c| c.name.as_ref() == "people_score_check")
        );
        assert!(checks.iter().any(|c| c.name.as_ref() == "people_check"));

        let column = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|e| match e {
                    SqliteEntity::Column(c) if c.name.as_ref() == name => Some(c),
                    _ => None,
                })
                .expect("column")
        };
        assert_eq!(column("last").collate.as_deref(), Some("NOCASE"));
        let full_name = column("full_name").generated.as_ref().expect("generated");
        assert_eq!(full_name.expression.as_ref(), "(first || ' ' || last)");
        assert_eq!(full_name.gen_type, crate::sqlite::GeneratedType::Stored);
        assert_eq!(
            column("double_score")
                .generated
                .as_ref()
                .expect("generated")
                .gen_type,
            crate::sqlite::GeneratedType::Virtual
        );
    }

    #[test]
    fn test_postgres_schema_and_index_options_are_preserved() {
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[PostgresTable(schema = "auth")]
pub struct Users {
    #[column(primary)]
    pub id: i32,
}

#[PostgresTable(schema = "app")]
pub struct Sessions {
    #[column(primary)]
    pub id: i32,
    #[column(references = Users::id)]
    pub user_id: i32,
}

#[PostgresIndex(concurrent, method = "gin", where = "user_id > 0")]
pub struct SessionsUserIdx(Sessions::user_id);
"#;

        let snap = postgres_snapshot(code);

        let has_auth_schema = snap
            .ddl
            .iter()
            .any(|e| matches!(e, PostgresEntity::Schema(s) if s.name.as_ref() == "auth"));
        let has_app_schema = snap
            .ddl
            .iter()
            .any(|e| matches!(e, PostgresEntity::Schema(s) if s.name.as_ref() == "app"));
        assert!(has_auth_schema, "missing auth schema entity");
        assert!(has_app_schema, "missing app schema entity");

        let fk = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::ForeignKey(fk) = e {
                Some(fk)
            } else {
                None
            }
        });
        let fk = fk.expect("expected foreign key");
        assert_eq!(fk.schema.as_ref(), "app");
        assert_eq!(fk.schema_to.as_ref(), "auth");
        assert_eq!(fk.name.as_ref(), "sessions_user_id_fkey");

        let idx = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::Index(i) = e {
                Some(i)
            } else {
                None
            }
        });
        let idx = idx.expect("expected index");
        assert!(idx.concurrently);
        assert_eq!(idx.method.as_deref(), Some("gin"));
        assert_eq!(idx.where_clause.as_deref(), Some("user_id > 0"));
        assert_eq!(idx.schema.as_ref(), "app");
        assert_eq!(idx.name.as_ref(), "sessions_user_idx");
    }

    #[test]
    fn test_postgres_deferrable_arrays_and_key_names() {
        // P13: deferrable FKs, Vec<T> arrays; P14: `{t}_pkey` / `{t}_{c}_key`.
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[PostgresTable]
pub struct Users {
    #[column(primary)]
    pub id: i32,
    #[column(unique)]
    pub email: String,
    pub tags: Vec<String>,
}

#[PostgresTable]
pub struct Sessions {
    #[column(primary)]
    pub id: i32,
    #[column(references = Users::id, deferrable, initially_deferred, on_delete = SET_NULL)]
    pub user_id: Option<i32>,
}
"#;

        let snap = postgres_snapshot(code);

        let tags = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::Column(c) if c.name.as_ref() == "tags" => Some(c),
                _ => None,
            })
            .expect("tags column");
        assert_eq!(tags.sql_type.as_ref(), "TEXT");
        assert_eq!(tags.dimensions, Some(1));

        let fk = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::ForeignKey(fk) => Some(fk),
                _ => None,
            })
            .expect("fk");
        assert!(fk.deferrable);
        assert!(fk.initially_deferred);
        assert_eq!(fk.on_delete.as_deref(), Some("SET NULL"));

        let unique = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::UniqueConstraint(u) => Some(u),
                _ => None,
            })
            .expect("unique");
        assert_eq!(unique.name.as_ref(), "users_email_key");

        let pk = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::PrimaryKey(pk) if pk.table.as_ref() == "users" => Some(pk),
                _ => None,
            })
            .expect("pk");
        assert_eq!(pk.name.as_ref(), "users_pkey");
    }

    #[test]
    fn inferred_postgres_types_are_never_custom() {
        use crate::postgres::ddl::PostgresEntity;

        // Every Rust type the parser maps to a PostgreSQL type by itself.
        let types = [
            ("Vec<u8>", "BYTEA"),
            ("[u8; 4]", "BYTEA"),
            ("ArrayVec<u8, 4>", "BYTEA"),
            ("[char; 4]", "CHAR"),
            ("ArrayString<4>", "VARCHAR"),
            ("Uuid", "UUID"),
            ("serde_json::Value", "JSONB"),
            ("DateTime<Utc>", "TIMESTAMPTZ"),
            ("NaiveDate", "DATE"),
            ("NaiveTime", "TIME"),
            ("NaiveDateTime", "TIMESTAMP"),
            ("Point<f64>", "POINT"),
            ("Rect<f64>", "BOX"),
            ("LineString<f64>", "PATH"),
            ("IpInet", "INET"),
            ("IpCidr", "CIDR"),
            ("MacAddress", "MACADDR"),
            ("BitVec", "VARBIT"),
            ("String", "TEXT"),
            ("i16", "SMALLINT"),
            ("i32", "INTEGER"),
            ("i64", "BIGINT"),
            ("f32", "REAL"),
            ("f64", "DOUBLE PRECISION"),
            ("bool", "BOOLEAN"),
        ];
        let fields: String = types
            .iter()
            .enumerate()
            .map(|(index, (rust, _))| format!("    pub c{index}: {rust},\n"))
            .collect();
        let snap = postgres_snapshot(&format!(
            "#[PostgresTable]\npub struct Everything {{\n{fields}}}\n"
        ));
        for (index, (rust, sql)) in types.iter().enumerate() {
            let column = snap
                .ddl
                .iter()
                .find_map(|entity| match entity {
                    PostgresEntity::Column(c) if c.name == format!("c{index}") => Some(c),
                    _ => None,
                })
                .expect("column");
            assert_eq!(column.type_schema, None, "{rust}");
            assert_eq!(column.type_sql(), *sql, "{rust}");
        }
    }

    #[test]
    fn unique_on_column_and_table_is_one_constraint() {
        use crate::postgres::ddl::PostgresEntity;

        let snap = postgres_snapshot(
            r#"
#[PostgresTable(
    unique(columns(email), name = "users_email_key", deferrable),
    unique(columns(phone), name = "phone_once")
)]
pub struct Users {
    #[column(primary)]
    pub id: i32,
    #[column(unique)]
    pub email: String,
    #[column(unique)]
    pub phone: String,
}
"#,
        );
        let mut uniques: Vec<_> = snap
            .ddl
            .iter()
            .filter_map(|entity| match entity {
                PostgresEntity::UniqueConstraint(u) => Some((u.name.as_ref(), u.deferrable)),
                _ => None,
            })
            .collect();
        uniques.sort_unstable();
        // `phone_once` has another name, so `phone` really has two.
        assert_eq!(
            uniques,
            [
                ("phone_once", false),
                ("users_email_key", true),
                ("users_phone_key", false),
            ]
        );
    }

    #[test]
    fn test_postgres_enum_named_like_builtin_type_is_an_enum() {
        // `TimeUnit` / `LineItemStatus` start like the built-in `time` /
        // `line` types; a declared enum must still get its type schema so
        // the column type renders quoted and qualified.
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[derive(PostgresEnum, Default, Clone)]
pub enum TimeUnit {
    #[default]
    Seconds,
    Minutes,
}

#[derive(PostgresEnum, Default, Clone)]
#[postgres_enum(schema = "billing")]
pub enum LineItemStatus {
    #[default]
    Open,
    Closed,
}

#[PostgresTable]
pub struct Timers {
    #[column(primary)]
    pub id: i32,
    #[column(enum)]
    pub unit: TimeUnit,
    #[column(enum)]
    pub status: LineItemStatus,
}
"#;

        let snap = postgres_snapshot(code);
        let column = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|e| match e {
                    PostgresEntity::Column(c) if c.name.as_ref() == name => Some(c.clone()),
                    _ => None,
                })
                .expect("column")
        };
        let unit = column("unit");
        assert_eq!(unit.type_schema.as_deref(), Some("public"));
        assert_eq!(unit.type_sql(), "\"TimeUnit\"");
        let status = column("status");
        assert_eq!(status.type_schema.as_deref(), Some("billing"));
        assert_eq!(status.type_sql(), "\"billing\".\"LineItemStatus\"");
    }

    #[test]
    fn test_postgres_text_and_integer_enums_create_no_type() {
        // `#[postgres_enum(text)]` stores the variant name in a text column;
        // explicit discriminants or an integer `#[repr]` store an integer
        // sized by the repr. Neither creates a type, so neither may be an
        // Enum entity or a column typed by the enum's name. The table comes
        // first: storage resolves once every enum is known.
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[PostgresTable]
pub struct Members {
    #[column(primary)]
    pub id: i32,
    #[column(enum, default = Role::Admin)]
    pub role: Role,
    #[column(enum)]
    pub previous_role: Option<Role>,
    #[column(enum, default = "High")]
    pub level: Level,
    #[column(enum)]
    pub rank: Rank,
    #[column(enum)]
    pub score: Score,
    #[column(enum)]
    pub mood: Mood,
}

#[derive(PostgresEnum, Default, Clone)]
#[postgres_enum(text)]
pub enum Role {
    #[default]
    Member,
    Admin,
}

#[derive(PostgresEnum, Default, Clone)]
pub enum Level {
    #[default]
    Low = 1,
    High = 2,
}

#[derive(PostgresEnum, Default, Clone)]
#[repr(u8)]
pub enum Rank {
    #[default]
    First,
    Second,
}

#[derive(PostgresEnum, Default, Clone)]
#[repr(i64)]
pub enum Score {
    #[default]
    Zero,
    One,
}

#[derive(PostgresEnum, Default, Clone)]
pub enum Mood {
    #[default]
    Happy,
    Sad,
}
"#;

        let result = SchemaParser::parse(code);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let snap = postgres_snapshot(code);
        let column = |name: &str| {
            snap.ddl
                .iter()
                .find_map(|e| match e {
                    PostgresEntity::Column(c) if c.name.as_ref() == name => Some(c.clone()),
                    _ => None,
                })
                .expect("column")
        };
        for (name, sql_type) in [
            ("role", "text"),
            ("previous_role", "text"),
            ("level", "integer"),
            ("rank", "smallint"),
            ("score", "bigint"),
        ] {
            let col = column(name);
            assert_eq!(col.type_sql(), sql_type, "{name}");
            assert_eq!(col.type_schema, None, "{name}");
        }
        assert_eq!(column("mood").type_sql(), "\"Mood\"");
        // A default naming a variant is what the column stores.
        assert_eq!(column("role").default.as_deref(), Some("'Admin'"));
        assert_eq!(column("level").default.as_deref(), Some("2"));

        let enums: Vec<_> = snap
            .ddl
            .iter()
            .filter_map(|e| match e {
                PostgresEntity::Enum(en) => Some(en.name.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(enums, ["Mood"]);
    }

    #[test]
    fn test_postgres_enum_column_without_declared_enum_warns() {
        // The enum lives outside the parsed files: the column keeps the
        // native type name, and nothing creates that type.
        let result = SchemaParser::parse(
            r#"
#[PostgresTable]
pub struct Members {
    #[column(primary)]
    pub id: i32,
    #[column(enum)]
    pub role: Role,
}
"#,
        );
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("`Members`.role") && w.contains("no enum `Role`")),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn test_postgres_enum_view_policy_entities() {
        // P8: enums, views, and policies materialize as snapshot entities.
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[derive(PostgresEnum, Default, Clone)]
pub enum OrderStatus {
    #[default]
    Pending,
    Shipped,
}

#[PostgresTable(RLS)]
pub struct Orders {
    #[column(primary)]
    pub id: i32,
    #[column(enum)]
    pub status: OrderStatus,
}

#[PostgresView(definition = "SELECT id FROM orders WHERE status = 'Pending'")]
pub struct PendingOrders {
    pub id: i32,
}

#[PostgresPolicy(AS = "PERMISSIVE", FOR = "SELECT", TO(authenticated), USING = "true")]
pub struct OrdersPolicy(Orders);
"#;

        let snap = postgres_snapshot(code);

        let pg_enum = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::Enum(en) => Some(en),
                _ => None,
            })
            .expect("enum entity");
        assert_eq!(pg_enum.name.as_ref(), "OrderStatus");
        assert_eq!(pg_enum.schema.as_ref(), "public");
        assert_eq!(
            pg_enum
                .values
                .iter()
                .map(std::convert::AsRef::as_ref)
                .collect::<Vec<_>>(),
            vec!["Pending", "Shipped"]
        );

        let status = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::Column(c) if c.name.as_ref() == "status" => Some(c),
                _ => None,
            })
            .expect("status column");
        assert_eq!(status.sql_type.as_ref(), "OrderStatus");
        assert_eq!(status.type_schema.as_deref(), Some("public"));

        let orders = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::Table(t) => Some(t),
                _ => None,
            })
            .expect("orders table");
        assert_eq!(orders.is_rls_enabled, Some(true));

        let view = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::View(v) => Some(v),
                _ => None,
            })
            .expect("view entity");
        assert_eq!(view.name.as_ref(), "pending_orders");
        assert_eq!(
            view.definition.as_deref(),
            Some("SELECT id FROM orders WHERE status = 'Pending'")
        );

        let policy = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                PostgresEntity::Policy(p) => Some(p),
                _ => None,
            })
            .expect("policy entity");
        assert_eq!(policy.name.as_ref(), "orders_policy");
        assert_eq!(policy.table.as_ref(), "orders");
        assert_eq!(policy.as_clause.as_deref(), Some("PERMISSIVE"));
        assert_eq!(policy.using.as_deref(), Some("true"));
    }

    #[test]
    fn test_sqlite_view_entity() {
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Users {
    #[column(primary)]
    pub id: i64,
}

#[SQLiteView(definition = "SELECT id FROM users")]
pub struct AllUsers {
    pub id: i64,
}
"#;

        let snap = sqlite_snapshot(code);
        let view = snap
            .ddl
            .iter()
            .find_map(|e| match e {
                SqliteEntity::View(v) => Some(v),
                _ => None,
            })
            .expect("view entity");
        assert_eq!(view.name.as_ref(), "all_users");
        assert_eq!(view.definition.as_deref(), Some("SELECT id FROM users"));
        assert!(!view.is_existing);
    }

    #[test]
    fn test_casing_config_is_ignored_for_names() {
        // P15: the macros always snake-case inferred names; a camelCase
        // casing config must not change parser output.
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct UserAccounts {
    #[column(primary)]
    pub id: i64,
    pub displayName: String,
}
"#;

        let result = SchemaParser::parse(code);
        let snapshot =
            Snapshot::from_parse_result(&result, Dialect::SQLite, Some(Casing::CamelCase));
        let snap = match snapshot {
            Snapshot::Sqlite(s) => s,
            Snapshot::Postgres(_) | Snapshot::MySQL(_) => panic!("expected SQLite snapshot"),
        };

        assert!(
            snap.ddl
                .iter()
                .any(|e| matches!(e, SqliteEntity::Table(t) if t.name.as_ref() == "user_accounts"))
        );
        assert!(
            snap.ddl
                .iter()
                .any(|e| matches!(e, SqliteEntity::Column(c) if c.name.as_ref() == "display_name"))
        );
    }

    #[test]
    fn test_schema_struct_scopes_tables() {
        // Membership scoping matches runtime semantics: with a schema struct
        // present, only member tables (and their indexes) are emitted.
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Users {
    #[column(primary)]
    pub id: i64,
}

#[SQLiteTable]
pub struct Orphan {
    #[column(primary)]
    pub id: i64,
}

#[derive(SQLiteSchema)]
pub struct Schema {
    pub users: Users,
}
"#;

        let snap = sqlite_snapshot(code);
        let table_names: Vec<&str> = snap
            .ddl
            .iter()
            .filter_map(|e| match e {
                SqliteEntity::Table(t) => Some(t.name.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(table_names, vec!["users"]);
    }

    #[test]
    fn test_no_schema_struct_keeps_all_tables() {
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable]
pub struct Users {
    #[column(primary)]
    pub id: i64,
}

#[SQLiteTable]
pub struct Posts {
    #[column(primary)]
    pub id: i64,
}
"#;

        let snap = sqlite_snapshot(code);
        let table_count = snap
            .ddl
            .iter()
            .filter(|e| matches!(e, SqliteEntity::Table(_)))
            .count();
        assert_eq!(table_count, 2);
    }

    #[test]
    fn test_sqlite_table_options_and_pk_name_are_preserved() {
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable(strict, without_rowid)]
pub struct Accounts {
    #[column(primary)]
    pub id: i64,
}
"#;

        let snap = sqlite_snapshot(code);
        let table = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::Table(t) = e {
                Some(t)
            } else {
                None
            }
        });
        let table = table.expect("expected sqlite table");
        assert!(table.strict, "strict should be preserved");
        assert!(table.without_rowid, "without_rowid should be preserved");

        let pk = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::PrimaryKey(pk) = e {
                Some(pk)
            } else {
                None
            }
        });
        let pk = pk.expect("expected sqlite primary key");
        // Canonical macro/introspection name (`types::sqlite::ddl::name_for_pk`).
        assert_eq!(pk.name.as_ref(), "accounts_pk");
    }

    #[test]
    fn test_sqlite_casing_preserves_explicit_names() {
        use crate::sqlite::SqliteEntity;

        let code = r#"
#[SQLiteTable(name = "users_tbl")]
pub struct UsersTable {
    #[column(name = "user_id", primary)]
    pub userId: i64,
    pub emailAddress: String,
}

#[SQLiteIndex(name = "users_tbl_email_idx")]
pub struct UsersEmailIdx(UsersTable::emailAddress);
"#;

        let result = SchemaParser::parse(code);
        let snapshot =
            Snapshot::from_parse_result(&result, Dialect::SQLite, Some(Casing::SnakeCase));
        let snap = match snapshot {
            Snapshot::Sqlite(s) => s,
            Snapshot::Postgres(_) | Snapshot::MySQL(_) => panic!("Expected SQLite snapshot"),
        };

        let table = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::Table(t) = e {
                Some(t)
            } else {
                None
            }
        });
        let table = table.expect("expected sqlite table");
        assert_eq!(table.name.as_ref(), "users_tbl");

        let user_id = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::Column(c) = e
                && c.name.as_ref() == "user_id"
            {
                Some(c)
            } else {
                None
            }
        });
        assert!(user_id.is_some(), "expected explicit column name user_id");

        let email_col = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::Column(c) = e
                && c.name.as_ref() == "email_address"
            {
                Some(c)
            } else {
                None
            }
        });
        assert!(
            email_col.is_some(),
            "expected inferred snake_case column name"
        );

        let index = snap.ddl.iter().find_map(|e| {
            if let SqliteEntity::Index(i) = e {
                Some(i)
            } else {
                None
            }
        });
        let index = index.expect("expected sqlite index");
        assert_eq!(index.name.as_ref(), "users_tbl_email_idx");
        assert_eq!(index.columns[0].value.as_ref(), "email_address");
    }

    #[test]
    fn test_postgres_casing_preserves_explicit_names() {
        use crate::postgres::ddl::PostgresEntity;

        let code = r#"
#[PostgresTable(schema = "auth", name = "users_tbl")]
pub struct UsersTable {
    #[column(name = "user_id", primary)]
    pub userId: i32,
    pub createdAt: String,
}

#[PostgresIndex(name = "users_tbl_created_idx")]
pub struct UsersCreatedIdx(UsersTable::createdAt);
"#;

        let result = SchemaParser::parse(code);
        let snapshot =
            Snapshot::from_parse_result(&result, Dialect::PostgreSQL, Some(Casing::SnakeCase));
        let snap = match snapshot {
            Snapshot::Postgres(s) => s,
            Snapshot::Sqlite(_) | Snapshot::MySQL(_) => panic!("Expected Postgres snapshot"),
        };

        let table = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::Table(t) = e {
                Some(t)
            } else {
                None
            }
        });
        let table = table.expect("expected postgres table");
        assert_eq!(table.schema.as_ref(), "auth");
        assert_eq!(table.name.as_ref(), "users_tbl");

        let user_id = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::Column(c) = e
                && c.name.as_ref() == "user_id"
            {
                Some(c)
            } else {
                None
            }
        });
        assert!(user_id.is_some(), "expected explicit column name user_id");

        let created_at = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::Column(c) = e
                && c.name.as_ref() == "created_at"
            {
                Some(c)
            } else {
                None
            }
        });
        assert!(
            created_at.is_some(),
            "expected inferred snake_case column name created_at"
        );

        let index = snap.ddl.iter().find_map(|e| {
            if let PostgresEntity::Index(i) = e {
                Some(i)
            } else {
                None
            }
        });
        let index = index.expect("expected postgres index");
        assert_eq!(index.name.as_ref(), "users_tbl_created_idx");
        assert_eq!(index.schema.as_ref(), "auth");
    }

    /// Test that changing a column from Option<String> to String generates table recreation
    #[test]
    fn test_nullable_to_not_null_generates_migration() {
        use crate::sqlite::collection::SQLiteDDL;
        use crate::sqlite::diff::compute_migration;

        // Previous schema: email is nullable (Option<String>)
        let prev_code = r#"
#[SQLiteTable]
pub struct User {
    #[column(primary)]
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
}
"#;

        // Current schema: email is NOT nullable (String)
        let cur_code = r#"
#[SQLiteTable]
pub struct User {
    #[column(primary)]
    pub id: i64,
    pub name: String,
    pub email: String,
}
"#;

        let prev_snap = sqlite_snapshot(prev_code);
        let cur_snap = sqlite_snapshot(cur_code);

        let prev_ddl = SQLiteDDL::from_entities(prev_snap.ddl.clone());
        let cur_ddl = SQLiteDDL::from_entities(cur_snap.ddl.clone());

        // Check that previous email column is nullable and current is not
        let prev_email = prev_ddl
            .columns
            .one("user", "email")
            .expect("email column in prev");
        let cur_email = cur_ddl
            .columns
            .one("user", "email")
            .expect("email column in cur");
        assert!(!prev_email.not_null, "Previous email should be nullable");
        assert!(cur_email.not_null, "Current email should be NOT NULL");

        // Compute migration
        let migration = compute_migration(&prev_ddl, &cur_ddl);

        // Should have SQL statements for table recreation
        assert!(
            !migration.sql_statements.is_empty(),
            "Should generate migration SQL for nullable change"
        );

        // Verify individual SQL statements for table recreation pattern
        assert_eq!(migration.sql_statements[0], "PRAGMA foreign_keys=OFF;");
        assert!(
            migration.sql_statements[1].starts_with("CREATE TABLE `__new_user`"),
            "Expected CREATE TABLE `__new_user`, got: {}",
            migration.sql_statements[1]
        );
        assert!(
            migration.sql_statements[1].contains("`email` TEXT NOT NULL"),
            "New table should have NOT NULL on email: {}",
            migration.sql_statements[1]
        );
        assert_eq!(
            migration.sql_statements[2],
            "INSERT INTO `__new_user`(`id`, `name`, `email`) SELECT `id`, `name`, `email` FROM `user`;"
        );
        assert_eq!(migration.sql_statements[3], "DROP TABLE `user`;");
        assert_eq!(
            migration.sql_statements[4],
            "ALTER TABLE `__new_user` RENAME TO `user`;"
        );
        assert_eq!(migration.sql_statements[5], "PRAGMA foreign_keys=ON;");
    }

    /// Test that changing a column from String to Option<String> generates table recreation
    #[test]
    fn test_not_null_to_nullable_generates_migration() {
        use crate::sqlite::collection::SQLiteDDL;
        use crate::sqlite::diff::compute_migration;

        // Previous schema: email is NOT nullable (String)
        let prev_code = r#"
#[SQLiteTable]
pub struct User {
    #[column(primary)]
    pub id: i64,
    pub email: String,
}
"#;

        // Current schema: email is nullable (Option<String>)
        let cur_code = r#"
#[SQLiteTable]
pub struct User {
    #[column(primary)]
    pub id: i64,
    pub email: Option<String>,
}
"#;

        let prev_snap = sqlite_snapshot(prev_code);
        let cur_snap = sqlite_snapshot(cur_code);

        let prev_ddl = SQLiteDDL::from_entities(prev_snap.ddl.clone());
        let cur_ddl = SQLiteDDL::from_entities(cur_snap.ddl.clone());

        // Compute migration
        let migration = compute_migration(&prev_ddl, &cur_ddl);

        // Should have SQL statements for table recreation
        assert!(
            !migration.sql_statements.is_empty(),
            "Should generate migration SQL for nullable change"
        );

        // Verify individual SQL statements for table recreation pattern
        assert_eq!(migration.sql_statements[0], "PRAGMA foreign_keys=OFF;");
        assert!(
            migration.sql_statements[1].starts_with("CREATE TABLE `__new_user`"),
            "Expected CREATE TABLE `__new_user`, got: {}",
            migration.sql_statements[1]
        );
        assert_eq!(migration.sql_statements[3], "DROP TABLE `user`;");
        assert_eq!(
            migration.sql_statements[4],
            "ALTER TABLE `__new_user` RENAME TO `user`;"
        );
        assert_eq!(migration.sql_statements[5], "PRAGMA foreign_keys=ON;");
    }
}
