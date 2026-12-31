//! [`PostgresSnapshot`], the PostgreSQL snapshot with every entity in one list.
//!
//! The load, save and JSON methods are in [`crate::snapshot`]. This module adds
//! what only PostgreSQL needs, mostly for comparing a live database with a
//! schema.

use crate::postgres::ddl::PostgresEntity;
use crate::postgres::grammar::{extract_nextval_sequence, is_serial_expression};
use crate::snapshot::{Snapshot, SnapshotEntity};
use crate::version::POSTGRES_SNAPSHOT_VERSION;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

impl SnapshotEntity for PostgresEntity {
    // drizzle-kit's name for the dialect.
    const DIALECT: &'static str = "postgresql";
    const SNAPSHOT_VERSION: &'static str = POSTGRES_SNAPSHOT_VERSION;
}

/// PostgreSQL schema snapshot in drizzle-kit's format 8, which lists every
/// entity.
///
/// A migrations folder holds format 10, which stores changes instead;
/// [`reconstruct`](crate::postgres::reconstruct) turns one into the other.
/// Fields and file access are on [`Snapshot`].
pub type PostgresSnapshot = Snapshot<PostgresEntity>;

//
// Allowed by orphan rules because `PostgresEntity` is local to this crate;
// the alias `PostgresSnapshot = Snapshot<PostgresEntity>` resolves to this
// concrete instantiation.

impl Snapshot<PostgresEntity> {
    /// Returns a snapshot of only `tables`, given as `(schema, table)` pairs.
    ///
    /// It keeps the columns, indexes, constraints and policies of these tables,
    /// the schemas they are in, and the enums, sequences and views of those
    /// schemas. Roles and privileges, which belong to no schema, are all kept.
    #[must_use]
    pub fn scoped_to_tables(&self, tables: &HashSet<(String, String)>) -> Self {
        let schemas: HashSet<&str> = tables.iter().map(|(s, _)| s.as_str()).collect();

        let mut scoped = Self::new();
        for entity in &self.ddl {
            match entity {
                PostgresEntity::Schema(s) => {
                    if schemas.contains(s.name.as_ref()) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Table(t) => {
                    if tables.contains(&(t.schema.to_string(), t.name.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Column(c) => {
                    if tables.contains(&(c.schema.to_string(), c.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Index(i) => {
                    if tables.contains(&(i.schema.to_string(), i.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::ForeignKey(f) => {
                    if tables.contains(&(f.schema.to_string(), f.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::PrimaryKey(p) => {
                    if tables.contains(&(p.schema.to_string(), p.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::UniqueConstraint(u) => {
                    if tables.contains(&(u.schema.to_string(), u.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::CheckConstraint(c) => {
                    if tables.contains(&(c.schema.to_string(), c.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Policy(p) => {
                    if tables.contains(&(p.schema.to_string(), p.table.to_string())) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Sequence(s) => {
                    if schemas.contains(s.schema.as_ref()) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::Enum(e) => {
                    if schemas.contains(e.schema.as_ref()) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                PostgresEntity::View(v) => {
                    if schemas.contains(v.schema.as_ref()) {
                        scoped.ddl.push(entity.clone());
                    }
                }
                _ => scoped.ddl.push(entity.clone()),
            }
        }
        scoped
    }

    /// Returns a snapshot of only what lives in `schemas`: those
    /// schemas, and the tables, columns, constraints, indexes, policies,
    /// sequences, enums and views in them. Roles and privileges, which
    /// belong to no schema, are kept.
    #[must_use]
    pub fn scoped_to_schemas<S: AsRef<str>>(&self, schemas: &[S]) -> Self {
        let keep = |schema: &str| schemas.iter().any(|name| name.as_ref() == schema);
        let mut scoped = Self::new();
        scoped.ddl = self
            .ddl
            .iter()
            .filter(|entity| match entity {
                PostgresEntity::Schema(s) => keep(&s.name),
                PostgresEntity::Table(t) => keep(&t.schema),
                PostgresEntity::Column(c) => keep(&c.schema),
                PostgresEntity::Index(i) => keep(&i.schema),
                PostgresEntity::ForeignKey(f) => keep(&f.schema),
                PostgresEntity::PrimaryKey(p) => keep(&p.schema),
                PostgresEntity::UniqueConstraint(u) => keep(&u.schema),
                PostgresEntity::CheckConstraint(c) => keep(&c.schema),
                PostgresEntity::Policy(p) => keep(&p.schema),
                PostgresEntity::Sequence(s) => keep(&s.schema),
                PostgresEntity::Enum(e) => keep(&e.schema),
                PostgresEntity::View(v) => keep(&v.schema),
                PostgresEntity::Role(_) | PostgresEntity::Privilege(_) => true,
            })
            .cloned()
            .collect();
        scoped
    }

    /// Removes the sequences that belong to serial columns.
    ///
    /// PostgreSQL creates and drops them with the column, so a diff must not
    /// see them. A sequence counts as one when a column of its schema has
    /// `nextval('<sequence>')` as the default. Introspection by this crate leaves
    /// them out already, more precisely, by ownership.
    pub fn filter_serial_sequences(&mut self) {
        self.filter_serial_sequences_except(&HashSet::new());
    }

    /// Like [`filter_serial_sequences`](Self::filter_serial_sequences), but keeps
    /// the sequences in `keep`, given as `(schema, name)`: those the schema
    /// declares itself.
    pub fn filter_serial_sequences_except(&mut self, keep: &HashSet<(String, String)>) {
        let serial_seqs: HashSet<(String, String)> = self
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Column(c) = e {
                    let default = c.default.as_deref()?;
                    if is_serial_expression(default, &c.schema) {
                        let name = extract_nextval_sequence(default)?;
                        return Some((c.schema.to_string(), name));
                    }
                }
                None
            })
            .collect();

        if !serial_seqs.is_empty() {
            self.ddl.retain(|e| {
                if let PostgresEntity::Sequence(s) = e {
                    let key = (s.schema.to_string(), s.name.to_string());
                    keep.contains(&key) || !serial_seqs.contains(&key)
                } else {
                    true
                }
            });
        }
    }

    /// Brings introspected columns into the form a schema gives them.
    ///
    /// - An integer column with a `nextval(...)` default becomes `SERIAL`,
    ///   `BIGSERIAL` or `SMALLSERIAL`, unless the snapshot lists the sequence.
    /// - `ordinal_position`, which only introspection knows, is removed.
    pub fn normalize_columns_for_push(&mut self) {
        // A sequence that is listed belongs to no column, so a column that reads
        // from it is not serial and keeps its default.
        let standalone_seqs = self.sequence_names();

        for entity in &mut self.ddl {
            if let PostgresEntity::Column(c) = entity {
                c.ordinal_position = None;
                // Built-in types have no schema in a schema's snapshot.
                if c.type_schema.as_deref() == Some("pg_catalog") {
                    c.type_schema = None;
                }
                // An integer with a nextval() default is a serial column.
                if let Some(ref default) = c.default
                    && is_serial_expression(default, &c.schema)
                    && !extract_nextval_sequence(default)
                        .is_some_and(|seq| standalone_seqs.contains(&(c.schema.to_string(), seq)))
                {
                    let serial_type = match c.sql_type.as_ref() {
                        "int4" | "integer" => Some("SERIAL"),
                        "int8" | "bigint" => Some("BIGSERIAL"),
                        "int2" | "smallint" => Some("SMALLSERIAL"),
                        _ => None,
                    };
                    if let Some(st) = serial_type {
                        c.sql_type = st.to_string().into();
                        c.default = None;
                    }
                }
            }
        }
    }

    /// Returns `(schema, name)` of every sequence.
    #[must_use]
    pub fn sequence_names(&self) -> HashSet<(String, String)> {
        self.ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Sequence(s) = e {
                    Some((s.schema.to_string(), s.name.to_string()))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Keeps only the sequences in `managed`, given as `(schema, name)`.
    ///
    /// A push uses it to leave alone the live sequences that the schema does
    /// not declare.
    pub fn retain_sequences(&mut self, managed: &HashSet<(String, String)>) {
        self.ddl.retain(|e| {
            if let PostgresEntity::Sequence(s) = e {
                managed.contains(&(s.schema.to_string(), s.name.to_string()))
            } else {
                true
            }
        });
    }

    /// Returns `(schema, name)` of every table.
    #[must_use]
    pub fn table_names(&self) -> HashSet<(String, String)> {
        let mut tables = HashSet::new();
        for entity in &self.ddl {
            if let PostgresEntity::Table(t) = entity {
                tables.insert((t.schema.to_string(), t.name.to_string()));
            }
        }
        tables
    }

    /// Returns the schemas that have a table, sorted.
    #[must_use]
    pub fn schema_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .table_names()
            .into_iter()
            .map(|(s, _)| s)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        names.sort();
        names
    }

    /// Prepares an introspected snapshot for the diff of a push to `desired`.
    ///
    /// The result leaves out what the schema does not manage, so a push does
    /// not drop it: other tables, and the sequences and roles that `desired`
    /// does not declare. Then it removes the differences that are only
    /// spelling (see
    /// [`normalize_columns_for_push`](Self::normalize_columns_for_push) and
    /// [`align_push_insensitive_fields`](Self::align_push_insensitive_fields)).
    #[must_use]
    pub fn prepare_for_push(&self, desired: &Self) -> Self {
        let tables = desired.table_names();
        let managed = desired.sequence_names();
        let mut scoped = self.scoped_to_tables(&tables);
        scoped.filter_serial_sequences_except(&managed);
        scoped.normalize_columns_for_push();
        scoped.retain_sequences(&managed);
        scoped.retain_roles_declared_by(desired);
        scoped.align_push_insensitive_fields(desired);
        scoped
    }

    /// Removes the differences that a push ignores, as drizzle-kit does.
    ///
    /// PostgreSQL rewrites the SQL expressions it stores: view definitions,
    /// checks, policies, generated columns, and index predicates and
    /// expressions. Comparing them as text would recreate the object on every
    /// push. So where both sides have such an expression, the live one takes
    /// the text of `desired`. A push therefore does not notice a changed
    /// expression.
    ///
    /// A role takes each option that `desired` does not declare from there, and
    /// its password and expiry, which the catalog does not tell.
    ///
    /// A constraint or index also takes the name in `desired` when it differs
    /// only in name from exactly one entity there with a derived name.
    ///
    /// [`prepare_for_push`](Self::prepare_for_push) runs this. Call it alone to
    /// compare a whole database, without leaving out other tables.
    pub fn align_push_insensitive_fields(&mut self, desired: &Self) {
        use crate::postgres::collection::{
            foreign_keys_equivalent, indexes_equivalent, pks_equivalent, uniques_equivalent,
        };
        use crate::postgres::ddl::{Generated, Index};

        let desired_ddl =
            crate::postgres::collection::PostgresDDL::from_entities(desired.ddl.clone());
        let copy_if_both =
            |live: &mut Option<std::borrow::Cow<'static, str>>,
             wanted: Option<&std::borrow::Cow<'static, str>>| {
                if live.is_some()
                    && let Some(wanted) = wanted
                {
                    *live = Some(wanted.clone());
                }
            };
        /// The single desired entity with a derived name that matches
        /// `live` apart from its name.
        fn single_match<'d, T>(
            live: &T,
            desired: &'d [T],
            same_but_name: impl Fn(&T, &T) -> bool,
            explicit: impl Fn(&T) -> bool,
        ) -> Option<&'d T> {
            let mut matches = desired
                .iter()
                .filter(|d| !explicit(d) && same_but_name(live, d));
            let found = matches.next()?;
            matches.next().is_none().then_some(found)
        }

        for entity in &mut self.ddl {
            match entity {
                PostgresEntity::Role(live) => {
                    let name = &live.name;
                    let Some(wanted) = desired_ddl.roles.list().iter().find(|r| r.name == *name)
                    else {
                        continue;
                    };
                    for (live, wanted) in [
                        (&mut live.superuser, wanted.superuser),
                        (&mut live.create_db, wanted.create_db),
                        (&mut live.create_role, wanted.create_role),
                        (&mut live.inherit, wanted.inherit),
                        (&mut live.can_login, wanted.can_login),
                        (&mut live.replication, wanted.replication),
                        (&mut live.bypass_rls, wanted.bypass_rls),
                    ] {
                        *live = live.filter(|_| wanted.is_some());
                    }
                    live.conn_limit = live.conn_limit.filter(|_| wanted.conn_limit.is_some());
                    live.password.clone_from(&wanted.password);
                    live.valid_until.clone_from(&wanted.valid_until);
                }
                PostgresEntity::View(view) => {
                    if let Some(wanted) = desired_ddl.views.one(&view.schema, &view.name) {
                        copy_if_both(&mut view.definition, wanted.definition.as_ref());
                    }
                }
                PostgresEntity::CheckConstraint(check) => {
                    if let Some(wanted) = desired_ddl
                        .checks
                        .for_table(&check.schema, &check.table)
                        .into_iter()
                        .find(|c| c.name == check.name)
                    {
                        check.value = wanted.value.clone();
                    }
                }
                PostgresEntity::Policy(policy) => {
                    if let Some(wanted) =
                        desired_ddl
                            .policies
                            .one(&policy.schema, &policy.table, &policy.name)
                    {
                        copy_if_both(&mut policy.using, wanted.using.as_ref());
                        copy_if_both(&mut policy.with_check, wanted.with_check.as_ref());
                    }
                }
                PostgresEntity::Column(column) => {
                    if let Some(wanted) =
                        desired_ddl
                            .columns
                            .one(&column.schema, &column.table, &column.name)
                        && let (Some(live), Some(wanted)) =
                            (column.generated.as_mut(), wanted.generated.as_ref())
                    {
                        *live = Generated {
                            expression: wanted.expression.clone(),
                            gen_type: live.gen_type,
                        };
                    }
                }
                PostgresEntity::Index(index) => {
                    let candidates = desired_ddl.indexes.for_table(&index.schema, &index.table);
                    if !candidates.iter().any(|d| d.name == index.name) {
                        let owned: Vec<Index> = candidates.iter().map(|i| (*i).clone()).collect();
                        if let Some(wanted) = single_match(
                            index,
                            &owned,
                            |live, wanted| {
                                let mut live = live.clone();
                                live.name.clone_from(&wanted.name);
                                indexes_equivalent(&live, wanted)
                            },
                            |i| i.name_explicit,
                        ) {
                            index.name.clone_from(&wanted.name);
                        }
                    }
                    if let Some(wanted) = desired_ddl.indexes.one(&index.schema, &index.name) {
                        copy_if_both(&mut index.where_clause, wanted.where_clause.as_ref());
                        if index.columns.len() == wanted.columns.len() {
                            for (live, wanted) in index.columns.iter_mut().zip(&wanted.columns) {
                                if live.key_column().is_none() && wanted.key_column().is_none() {
                                    live.value.clone_from(&wanted.value);
                                }
                            }
                        }
                    }
                }
                PostgresEntity::PrimaryKey(pk) => {
                    if desired_ddl.pks.one(&pk.schema, &pk.name).is_none()
                        && let Some(wanted) = single_match(
                            pk,
                            desired_ddl.pks.list(),
                            |live, wanted| {
                                let mut live = live.clone();
                                live.name.clone_from(&wanted.name);
                                pks_equivalent(&live, wanted)
                            },
                            |p| p.name_explicit,
                        )
                    {
                        pk.name.clone_from(&wanted.name);
                    }
                }
                PostgresEntity::UniqueConstraint(unique) => {
                    if desired_ddl
                        .uniques
                        .one(&unique.schema, &unique.name)
                        .is_none()
                        && let Some(wanted) = single_match(
                            unique,
                            desired_ddl.uniques.list(),
                            |live, wanted| {
                                let mut live = live.clone();
                                live.name.clone_from(&wanted.name);
                                uniques_equivalent(&live, wanted)
                            },
                            |u| u.name_explicit,
                        )
                    {
                        unique.name.clone_from(&wanted.name);
                    }
                }
                PostgresEntity::ForeignKey(fk) => {
                    if desired_ddl.fks.one(&fk.schema, &fk.name).is_none()
                        && let Some(wanted) = single_match(
                            fk,
                            desired_ddl.fks.list(),
                            |live, wanted| {
                                let mut live = live.clone();
                                live.name.clone_from(&wanted.name);
                                foreign_keys_equivalent(&live, wanted)
                            },
                            |f| f.name_explicit,
                        )
                    {
                        fk.name.clone_from(&wanted.name);
                    }
                }
                _ => {}
            }
        }
    }

    /// Keeps only the live roles (and the privileges granted to them) that
    /// `desired` declares, so the diff never drops a role nothing manages:
    /// the database's own, a hosting provider's (`rdsadmin`, `anon`), or an
    /// application's login role.
    fn retain_roles_declared_by(&mut self, desired: &Self) {
        let declared: HashSet<&str> = desired
            .ddl
            .iter()
            .filter_map(|entity| match entity {
                PostgresEntity::Role(role) => Some(role.name.as_ref()),
                _ => None,
            })
            .collect();
        self.ddl.retain(|entity| match entity {
            PostgresEntity::Role(role) => declared.contains(role.name.as_ref()),
            PostgresEntity::Privilege(privilege) => declared.contains(privilege.grantee.as_ref()),
            _ => true,
        });
    }
}

/// The rename log of a [`SnapshotV7`].
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Meta {
    #[serde(default)]
    pub schemas: HashMap<String, String>,
    #[serde(default)]
    pub tables: HashMap<String, String>,
    #[serde(default)]
    pub columns: HashMap<String, String>,
}

/// A snapshot in the v7 object format of older drizzle-kit versions.
///
/// [`upgrade_to_latest`](crate::upgrade_to_latest) converts the JSON of one.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotV7 {
    pub version: String,
    pub dialect: String,
    pub id: String,
    pub prev_id: String,
    pub tables: HashMap<String, serde_json::Value>,
    pub enums: HashMap<String, serde_json::Value>,
    pub schemas: HashMap<String, serde_json::Value>,
    pub sequences: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub views: HashMap<String, serde_json::Value>,
    #[serde(rename = "_meta")]
    pub meta: Meta,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postgres::ddl::{Column, Schema, Sequence, Table};
    use crate::version::ORIGIN_UUID;

    fn make_table(schema: &str, name: &str) -> PostgresEntity {
        PostgresEntity::Table(Table {
            schema: schema.to_string().into(),
            name: name.to_string().into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        })
    }

    fn make_column(schema: &str, table: &str, name: &str, sql_type: &str) -> Column {
        Column::new(
            schema.to_string(),
            table.to_string(),
            name.to_string(),
            sql_type.to_string(),
        )
    }

    fn make_sequence(schema: &str, name: &str) -> PostgresEntity {
        PostgresEntity::Sequence(Sequence {
            schema: schema.to_string().into(),
            name: name.to_string().into(),
            increment_by: None,
            min_value: None,
            max_value: None,
            start_with: None,
            cache_size: None,
            cycle: None,
        })
    }

    #[test]
    fn test_new_snapshot() {
        let snapshot = PostgresSnapshot::new();
        assert_eq!(snapshot.version, "8");
        assert_eq!(snapshot.dialect, "postgresql");
        assert_eq!(snapshot.prev_ids, vec![ORIGIN_UUID]);
        assert!(snapshot.ddl.is_empty());
        assert!(snapshot.renames.is_empty());
    }

    #[test]
    fn test_add_entity() {
        let mut snapshot = PostgresSnapshot::new();

        let schema = Schema::new("public");
        snapshot.add_entity(PostgresEntity::Schema(schema));

        let table = Table {
            schema: "public".into(),
            name: "users".into(),
            is_unlogged: None,
            is_temporary: None,
            inherits: None,
            tablespace: None,
            is_rls_enabled: None,
            comment: None,
        };
        snapshot.add_entity(PostgresEntity::Table(table));

        assert_eq!(snapshot.ddl.len(), 2);
    }

    #[test]
    fn test_schema_names() {
        let mut snap = PostgresSnapshot::new();
        snap.add_entity(make_table("public", "users"));
        snap.add_entity(make_table("auth", "sessions"));
        snap.add_entity(make_table("public", "posts"));

        let names = snap.schema_names();
        assert_eq!(names, vec!["auth", "public"]);
    }

    #[test]
    fn test_schema_names_empty() {
        let snap = PostgresSnapshot::new();
        assert!(snap.schema_names().is_empty());
    }

    #[test]
    fn test_filter_serial_sequences() {
        let mut snap = PostgresSnapshot::new();
        snap.add_entity(make_table("public", "users"));
        // Serial column with nextval default
        let mut col = make_column("public", "users", "id", "int4");
        col.default = Some("nextval('users_id_seq'::regclass)".into());
        snap.add_entity(PostgresEntity::Column(col));
        // The auto-created sequence
        snap.add_entity(make_sequence("public", "users_id_seq"));
        // An unrelated sequence that should survive
        snap.add_entity(make_sequence("public", "custom_seq"));

        snap.filter_serial_sequences();

        let seq_names: Vec<&str> = snap
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Sequence(s) = e {
                    Some(s.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(seq_names, vec!["custom_seq"]);
    }

    #[test]
    fn test_normalize_columns_for_push() {
        let mut snap = PostgresSnapshot::new();
        // int4 + nextval → should become SERIAL
        let mut col = make_column("public", "users", "id", "int4");
        col.default = Some("nextval('users_id_seq'::regclass)".into());
        col.ordinal_position = Some(1);
        col.type_schema = Some("pg_catalog".into());
        snap.add_entity(PostgresEntity::Column(col));

        // bigint + nextval → BIGSERIAL
        let mut col2 = make_column("public", "users", "big_id", "bigint");
        col2.default = Some("nextval('users_big_id_seq'::regclass)".into());
        snap.add_entity(PostgresEntity::Column(col2));

        // Regular column — should be untouched (except ordinal/type_schema)
        let mut col3 = make_column("public", "users", "name", "text");
        col3.ordinal_position = Some(3);
        snap.add_entity(PostgresEntity::Column(col3));

        snap.normalize_columns_for_push();

        let columns: Vec<&Column> = snap
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Column(c) = e {
                    Some(c)
                } else {
                    None
                }
            })
            .collect();

        // id: int4+nextval → SERIAL, no default, no ordinal, no type_schema
        assert_eq!(columns[0].sql_type.as_ref(), "SERIAL");
        assert!(columns[0].default.is_none());
        assert!(columns[0].ordinal_position.is_none());
        assert!(columns[0].type_schema.is_none());

        // big_id: bigint+nextval → BIGSERIAL
        assert_eq!(columns[1].sql_type.as_ref(), "BIGSERIAL");
        assert!(columns[1].default.is_none());

        // name: unchanged type, ordinal stripped
        assert_eq!(columns[2].sql_type.as_ref(), "text");
        assert!(columns[2].ordinal_position.is_none());
    }

    #[test]
    fn prepare_for_push_leaves_undeclared_roles_alone() {
        use crate::postgres::ddl::{Privilege, PrivilegeType, Role};

        let mut live = PostgresSnapshot::new();
        live.add_entity(PostgresEntity::Schema(Schema::new("public")));
        live.add_entity(make_table("public", "users"));
        live.add_entity(PostgresEntity::Role(Role::new("app_login")));
        live.add_entity(PostgresEntity::Privilege(Privilege::new(
            "public",
            "users",
            "app_login",
            PrivilegeType::Select,
        )));

        let mut desired = PostgresSnapshot::new();
        desired.add_entity(make_table("public", "users"));

        let result = live.prepare_for_push(&desired);
        assert!(
            !result
                .ddl
                .iter()
                .any(|e| matches!(e, PostgresEntity::Role(_) | PostgresEntity::Privilege(_))),
            "{:?}",
            result.ddl
        );
        let plan = crate::diff(
            &crate::schema::Snapshot::Postgres(result),
            &crate::schema::Snapshot::Postgres(desired),
        )
        .expect("diff");
        assert!(
            plan.statements.iter().all(|sql| !sql.contains("ROLE")),
            "{:?}",
            plan.statements
        );
    }

    #[test]
    fn push_ignores_the_role_options_that_are_not_declared() {
        use crate::postgres::ddl::Role;

        let snapshot = |role: Role| {
            let mut snapshot = PostgresSnapshot::new();
            snapshot.add_entity(PostgresEntity::Role(role));
            snapshot
        };
        let mut role = Role::new("app");
        role.can_login = Some(true);
        role.bypass_rls = Some(true);
        role.conn_limit = Some(4);
        let live = snapshot(role);

        let mut role = Role::new("app");
        role.password = Some("secret".into());
        role.valid_until = Some("2030-01-01".into());
        role.can_login = Some(false);
        let desired = snapshot(role);

        let plan = crate::diff(
            &crate::schema::Snapshot::Postgres(live.prepare_for_push(&desired)),
            &crate::schema::Snapshot::Postgres(desired),
        )
        .expect("diff");
        assert_eq!(plan.statements, ["ALTER ROLE \"app\" WITH NOLOGIN;"]);
    }

    #[test]
    fn test_prepare_for_push() {
        // Live snapshot has extra tables/sequences
        let mut live = PostgresSnapshot::new();
        live.add_entity(PostgresEntity::Schema(Schema::new("public")));
        live.add_entity(make_table("public", "users"));
        live.add_entity(make_table("public", "unmanaged"));
        let mut col = make_column("public", "users", "id", "int4");
        col.default = Some("nextval('users_id_seq'::regclass)".into());
        col.ordinal_position = Some(1);
        col.type_schema = Some("pg_catalog".into());
        live.add_entity(PostgresEntity::Column(col));
        live.add_entity(make_sequence("public", "users_id_seq"));

        // Desired only has "users"
        let mut desired = PostgresSnapshot::new();
        desired.add_entity(make_table("public", "users"));

        let result = live.prepare_for_push(&desired);

        // "unmanaged" table should be filtered out
        let table_names: Vec<&str> = result
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Table(t) = e {
                    Some(t.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(table_names, vec!["users"]);

        // Serial sequence should be filtered
        let seq_count = result
            .ddl
            .iter()
            .filter(|e| matches!(e, PostgresEntity::Sequence(_)))
            .count();
        assert_eq!(seq_count, 0);

        // Column should be normalized to SERIAL
        let col = result
            .ddl
            .iter()
            .find_map(|e| {
                if let PostgresEntity::Column(c) = e {
                    Some(c)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(col.sql_type.as_ref(), "SERIAL");
        assert!(col.default.is_none());
        assert!(col.ordinal_position.is_none());
        assert!(col.type_schema.is_none());
    }

    #[test]
    fn test_prepare_for_push_keeps_declared_hand_managed_sequence() {
        // A standalone sequence with a serial-shaped name, used as an
        // explicit column default. Because `desired` declares it, the
        // name-pattern heuristic must not eat it and the column must NOT be
        // rewritten to SERIAL.
        let mut live = PostgresSnapshot::new();
        live.add_entity(PostgresEntity::Schema(Schema::new("public")));
        live.add_entity(make_table("public", "invoices"));
        let mut col = make_column("public", "invoices", "number", "int8");
        col.default = Some("nextval('invoices_number_seq'::regclass)".into());
        live.add_entity(PostgresEntity::Column(col));
        live.add_entity(make_sequence("public", "invoices_number_seq"));

        let mut desired = PostgresSnapshot::new();
        desired.add_entity(make_table("public", "invoices"));
        desired.add_entity(make_sequence("public", "invoices_number_seq"));

        let result = live.prepare_for_push(&desired);

        let seq_count = result
            .ddl
            .iter()
            .filter(|e| matches!(e, PostgresEntity::Sequence(_)))
            .count();
        assert_eq!(seq_count, 1, "declared hand-managed sequence must survive");

        let col = result
            .ddl
            .iter()
            .find_map(|e| {
                if let PostgresEntity::Column(c) = e {
                    Some(c)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(
            col.sql_type.as_ref(),
            "int8",
            "column on a hand-managed sequence must not become BIGSERIAL"
        );
        assert!(
            col.default.is_some(),
            "explicit nextval default must remain"
        );
    }

    #[test]
    fn prepare_for_push_ignores_reformatted_expressions_and_database_names() {
        use crate::postgres::ddl::{
            CheckConstraint, Generated, GeneratedType, Policy, UniqueConstraint, View,
        };
        use std::borrow::Cow;

        let generated = |expression: &'static str| Generated {
            expression: Cow::Borrowed(expression),
            gen_type: GeneratedType::Stored,
        };

        // As introspected: PostgreSQL's own spelling of every expression,
        // and the name it gave the unique constraint.
        let mut live = PostgresSnapshot::new();
        live.add_entity(make_table("public", "users"));
        let mut total = make_column("public", "users", "total", "int4");
        total.generated = Some(generated("(price * 2)"));
        live.add_entity(PostgresEntity::Column(total));
        live.add_entity(PostgresEntity::CheckConstraint(CheckConstraint::new(
            "public",
            "users",
            "users_status_check",
            "CHECK ((status <> 'bad'::text))",
        )));
        let mut policy = Policy::new("public", "users", "own");
        policy.using = Some(Cow::Borrowed("(owner = CURRENT_USER)"));
        live.add_entity(PostgresEntity::Policy(policy));
        let mut view = View::new("public", "v");
        view.definition = Some(Cow::Borrowed(" SELECT users.total\n   FROM users;"));
        live.add_entity(PostgresEntity::View(view));
        live.add_entity(PostgresEntity::UniqueConstraint(
            UniqueConstraint::from_strings(
                "public".into(),
                "users".into(),
                "users_total_key".into(),
                vec!["total".into()],
            ),
        ));

        // As the schema declares it.
        let mut desired = PostgresSnapshot::new();
        desired.add_entity(make_table("public", "users"));
        let mut total = make_column("public", "users", "total", "integer");
        total.generated = Some(generated("price * 2"));
        desired.add_entity(PostgresEntity::Column(total));
        desired.add_entity(PostgresEntity::CheckConstraint(CheckConstraint::new(
            "public",
            "users",
            "users_status_check",
            "status <> 'bad'",
        )));
        let mut policy = Policy::new("public", "users", "own");
        policy.using = Some(Cow::Borrowed("owner = current_user"));
        desired.add_entity(PostgresEntity::Policy(policy));
        let mut view = View::new("public", "v");
        view.definition = Some(Cow::Borrowed("select total from users"));
        desired.add_entity(PostgresEntity::View(view));
        let mut unique = UniqueConstraint::from_strings(
            "public".into(),
            "users".into(),
            "users_total_unique".into(),
            vec!["total".into()],
        );
        unique.name_explicit = false;
        desired.add_entity(PostgresEntity::UniqueConstraint(unique));

        let live = live.prepare_for_push(&desired);
        let plan = crate::diff(
            &crate::schema::Snapshot::Postgres(live),
            &crate::schema::Snapshot::Postgres(desired),
        )
        .expect("diff");
        assert!(plan.statements.is_empty(), "{:#?}", plan.statements);
    }

    #[test]
    fn test_prepare_for_push_drops_unmanaged_standalone_sequence() {
        // A live standalone sequence the desired schema does not declare is
        // unmanaged: it must vanish from the comparison entirely (no DROP
        // SEQUENCE diff), and since introspection guarantees it is not
        // serial-owned, its referencing column keeps its default only if the
        // sequence was declared — here it is not, so serial detection applies.
        let mut live = PostgresSnapshot::new();
        live.add_entity(PostgresEntity::Schema(Schema::new("public")));
        live.add_entity(make_table("public", "users"));
        live.add_entity(make_sequence("public", "audit_seq"));

        let mut desired = PostgresSnapshot::new();
        desired.add_entity(make_table("public", "users"));

        let result = live.prepare_for_push(&desired);

        let seq_count = result
            .ddl
            .iter()
            .filter(|e| matches!(e, PostgresEntity::Sequence(_)))
            .count();
        assert_eq!(
            seq_count, 0,
            "unmanaged sequence must not enter the diff at all"
        );
    }

    #[test]
    fn test_scoped_to_tables_keeps_relevant_entities() {
        let mut snap = PostgresSnapshot::new();
        snap.add_entity(PostgresEntity::Schema(Schema::new("public")));
        snap.add_entity(PostgresEntity::Schema(Schema::new("other")));
        snap.add_entity(make_table("public", "users"));
        snap.add_entity(make_table("other", "logs"));
        snap.add_entity(make_sequence("public", "my_seq"));
        snap.add_entity(make_sequence("other", "other_seq"));

        let tables: HashSet<(String, String)> =
            [("public".to_string(), "users".to_string())].into();
        let scoped = snap.scoped_to_tables(&tables);

        // Only "public" schema, "users" table, and "public" sequence
        let schemas: Vec<&str> = scoped
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Schema(s) = e {
                    Some(s.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(schemas, vec!["public"]);

        let tables: Vec<&str> = scoped
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Table(t) = e {
                    Some(t.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(tables, vec!["users"]);

        let seqs: Vec<&str> = scoped
            .ddl
            .iter()
            .filter_map(|e| {
                if let PostgresEntity::Sequence(s) = e {
                    Some(s.name.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(seqs, vec!["my_seq"]);
    }
}
