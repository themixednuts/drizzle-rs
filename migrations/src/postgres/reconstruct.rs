//! drizzle-kit's format 9 and 10 `PostgreSQL` snapshots: reading them, and
//! writing format 10.
//!
//! From format 9 on, drizzle-kit stores the full schema only in the first
//! snapshot of a migrations folder (`"type": "base"`, with `ddl`). Every
//! later snapshot (`"type": "diff"`) stores the `deltas` that turn the state
//! of its first parent into its own state. Format 10 is format 9 without the
//! `concurrently` field of indexes.
//!
//! This module follows drizzle-kit's `dialects/postgres/reconstruct.ts` and
//! `upToV10`: it applies the deltas along the first parents from the base
//! snapshot, and turns each snapshot into the full-state shape that the rest
//! of this crate reads ([`PostgresSnapshot`]). A rename moves the entities
//! that name the renamed one (the columns of a renamed table, the indexes of
//! a renamed column, ...) the way drizzle-kit's DDL edges do, and a merge
//! applies the deltas that only its other parents reach, in folder-name
//! order.

use super::PostgresSnapshot;
use super::footprint::Footprint;
use crate::version::{ORIGIN_UUID, POSTGRES_SNAPSHOT_VERSION};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

type Row = Map<String, Value>;

/// The snapshot formats that store base and diff snapshots.
const DELTA_VERSIONS: [&str; 2] = ["9", "10"];

/// Whether `json` is a drizzle-kit format 9 or 10 `PostgreSQL` snapshot,
/// which [`reconstruct`] and [`reconstruct_folder`] read.
#[must_use]
pub fn is_delta_snapshot(json: &Value) -> bool {
    json.get("version")
        .and_then(Value::as_str)
        .is_some_and(|version| DELTA_VERSIONS.contains(&version))
        && matches!(
            json.get("type").and_then(Value::as_str),
            Some("base" | "diff")
        )
}

/// The full state of snapshot `id` of the migrations folder `out_dir`.
///
/// `out_dir` holds `<folder>/snapshot.json` files of format 9 or 10, as
/// drizzle-kit writes them. Snapshots of other formats in the folder are
/// ignored.
///
/// # Errors
///
/// Returns an [`io::Error`] when the folder cannot be read, a snapshot is
/// not valid JSON, or the snapshot does not reconstruct (see
/// [`reconstruct`]).
pub fn reconstruct_folder(out_dir: &Path, id: &str) -> io::Result<PostgresSnapshot> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(out_dir)? {
        let entry = entry?;
        let path = entry.path().join("snapshot.json");
        if entry.file_type()?.is_dir() && path.is_file() {
            folders.push((entry.file_name(), path));
        }
    }
    folders.sort();

    let mut snapshots = Vec::new();
    for (_, path) in folders {
        let json: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)
            .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        if is_delta_snapshot(&json) {
            snapshots.push(json);
        }
    }
    reconstruct(&snapshots, id)
}

/// The full state of snapshot `id` of `snapshots`, the format 9 or 10
/// snapshots of one migrations folder in folder-name order (a merge applies
/// its other branches in that order). A base snapshot reconstructs on its
/// own.
///
/// # Errors
///
/// Returns an [`io::Error`] of kind [`io::ErrorKind::InvalidData`] when
/// `id` or one of its ancestors is missing, its history does not reach a
/// base snapshot, a delta gives one key to two different entities, or the
/// state holds entities drizzle-rs does not support.
pub fn reconstruct(snapshots: &[Value], id: &str) -> io::Result<PostgresSnapshot> {
    let history = History::new(snapshots)?;
    let state = history.reconstruct(id, &mut HashMap::new())?;
    let snapshot = history.lookup(id)?;
    serde_json::from_value(full_snapshot(snapshot, state))
        .map_err(|e| invalid(format!("snapshot {id} does not convert to a snapshot: {e}")))
}

/// Reads the snapshots of one migrations folder, `paths` in folder-name
/// order, and turns every format 9 or 10 snapshot into the full-state shape.
///
/// # Errors
///
/// Returns an [`io::Error`] when a file cannot be read, is not valid JSON,
/// has a format this crate does not read, or does not reconstruct (see
/// [`reconstruct_folder`]).
pub(crate) fn load_snapshots(paths: &[PathBuf]) -> io::Result<Vec<PostgresSnapshot>> {
    let mut snapshots = Vec::with_capacity(paths.len());
    for path in paths {
        let json: Value = serde_json::from_str(&std::fs::read_to_string(path)?)
            .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        check_version(&json).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        snapshots.push(json);
    }
    to_full_snapshots(snapshots)?
        .into_iter()
        .zip(paths)
        .map(|(json, path)| {
            serde_json::from_value(json).map_err(|e| invalid(format!("{}: {e}", path.display())))
        })
        .collect()
}

/// Accepts the current full-state format and drizzle-kit's formats 9 and
/// 10, and explains every other version.
fn check_version(json: &Value) -> Result<(), String> {
    let Some(version) = json.get("version").and_then(Value::as_str) else {
        return Err("the snapshot has no \"version\"".into());
    };
    if version == POSTGRES_SNAPSHOT_VERSION || is_delta_snapshot(json) {
        return Ok(());
    }
    let newest: u32 = DELTA_VERSIONS[DELTA_VERSIONS.len() - 1]
        .parse()
        .expect("a version number");
    if version.parse::<u32>().is_ok_and(|v| v > newest) {
        Err(format!(
            "snapshot format {version} is newer than drizzle-rs reads (up to {newest}); \
             update drizzle-rs"
        ))
    } else {
        Err(format!(
            "snapshot format {version} is outdated; run `drizzle up` to upgrade the folder"
        ))
    }
}

/// Turns every format 9 or 10 snapshot of `snapshots` into the full-state
/// shape of [`PostgresSnapshot`], and keeps the others as they are.
///
/// `snapshots` must be the snapshots of one migrations folder in folder-name
/// order, because a merge applies its other branches in that order.
fn to_full_snapshots(snapshots: Vec<Value>) -> io::Result<Vec<Value>> {
    let deltas: Vec<Value> = snapshots
        .iter()
        .filter(|json| is_delta_snapshot(json))
        .cloned()
        .collect();
    if deltas.is_empty() {
        return Ok(snapshots);
    }
    let history = History::new(&deltas)?;
    let mut states = HashMap::new();
    snapshots
        .into_iter()
        .map(|json| {
            if !is_delta_snapshot(&json) {
                return Ok(json);
            }
            let id = json.get("id").and_then(Value::as_str).unwrap_or_default();
            let state = history.reconstruct(id, &mut states)?;
            Ok(full_snapshot(&json, state))
        })
        .collect()
}

/// drizzle-kit's order of entity types, which its snapshots list entities
/// in.
const ENTITY_TYPES: [&str; 14] = [
    "schemas",
    "tables",
    "enums",
    "columns",
    "indexes",
    "fks",
    "pks",
    "uniques",
    "checks",
    "sequences",
    "roles",
    "privileges",
    "policies",
    "views",
];

/// The full-state document of `snapshot` with the entities `state`, listed
/// by entity type like drizzle-kit lists them.
fn full_snapshot(snapshot: &Value, state: State) -> Value {
    let mut rows = state.rows;
    rows.sort_by_key(|(_, row)| {
        let entity_type = row.get("entityType").and_then(Value::as_str);
        ENTITY_TYPES
            .iter()
            .position(|known| Some(*known) == entity_type)
    });
    let ddl: Vec<Value> = rows
        .into_iter()
        .map(|(_, row)| Value::Object(row))
        .collect();
    let mut full = serde_json::json!({
        "version": POSTGRES_SNAPSHOT_VERSION,
        "dialect": "postgresql",
        "id": snapshot.get("id").cloned().unwrap_or(Value::Null),
        "prevIds": snapshot.get("prevIds").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
        "ddl": ddl,
        "renames": [],
    });
    crate::upgrade::patch_postgres_required_nulls(&mut full);
    full
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

// =============================================================================
// Snapshot history
// =============================================================================

/// The format 10 snapshots of a folder by id, in folder-name order.
struct History {
    order: Vec<String>,
    by_id: HashMap<String, Value>,
}

impl History {
    fn new(snapshots: &[Value]) -> io::Result<Self> {
        let mut order = Vec::new();
        let mut by_id = HashMap::new();
        for json in snapshots {
            let id = json
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("a snapshot has no \"id\""))?
                .to_string();
            // drizzle-kit keeps the last file of a duplicated id.
            if by_id.insert(id.clone(), up_to_v10(json.clone())).is_none() {
                order.push(id);
            }
        }
        Ok(Self { order, by_id })
    }

    fn lookup(&self, id: &str) -> io::Result<&Value> {
        self.by_id.get(id).ok_or_else(|| {
            invalid(format!(
                "Cannot reconstruct snapshot {id}: it is not in the migrations folder. \
                 Check the snapshot id, or restore the migration folder from git."
            ))
        })
    }

    /// `ids` and all their ancestors, stopping at the ids in `known`.
    fn history_of(&self, ids: &[String], known: &HashSet<String>) -> io::Result<HashSet<String>> {
        let mut found = HashSet::new();
        let mut stack = ids.to_vec();
        while let Some(id) = stack.pop() {
            if id == ORIGIN_UUID || found.contains(&id) || known.contains(&id) {
                continue;
            }
            stack.extend(prev_ids(self.lookup(&id)?));
            found.insert(id);
        }
        Ok(found)
    }

    /// The state after snapshot `id`. `states` keeps the state of every
    /// snapshot reconstructed so far, so that the snapshots of a folder are
    /// each reconstructed once.
    fn reconstruct(&self, id: &str, states: &mut HashMap<String, State>) -> io::Result<State> {
        // The diff snapshots on the path of first parents from `id` back to a
        // known state or to the base snapshot.
        let mut diffs = Vec::new();
        let mut current = id.to_string();
        let mut state = loop {
            if let Some(state) = states.get(&current) {
                break state.clone();
            }
            let snapshot = self.lookup(&current)?;
            if !is_diff(snapshot) {
                let mut state = State::default();
                for row in list(snapshot, "ddl") {
                    state.create(row, snapshot)?;
                }
                states.insert(current.clone(), state.clone());
                break state;
            }
            diffs.push(snapshot);
            current = match prev_ids(snapshot).into_iter().next() {
                Some(parent) if parent != ORIGIN_UUID => parent,
                _ => {
                    return Err(invalid(format!(
                        "Cannot reconstruct snapshot {id}: its history does not reach a base \
                         snapshot. Restore the first migration folder from git."
                    )));
                }
            };
        };
        for diff in diffs.into_iter().rev() {
            let parents = prev_ids(diff);
            if parents.len() > 1 {
                self.apply_other_parents(&mut state, &parents)?;
            }
            state.apply(diff)?;
            states.insert(id_of(diff).to_string(), state.clone());
        }
        Ok(state)
    }

    /// Applies the diff snapshots that only the parents after the first
    /// reach, in folder-name order.
    fn apply_other_parents(&self, state: &mut State, parents: &[String]) -> io::Result<()> {
        let (first, others) = parents.split_first().expect("a merge has parents");
        let first_history = self.history_of(std::slice::from_ref(first), &HashSet::new())?;
        let rest = self.history_of(others, &first_history)?;
        for id in &self.order {
            let snapshot = &self.by_id[id];
            if rest.contains(id) && is_diff(snapshot) {
                state.apply(snapshot)?;
            }
        }
        Ok(())
    }
}

fn is_diff(snapshot: &Value) -> bool {
    snapshot.get("type").and_then(Value::as_str) == Some("diff")
}

fn prev_ids(snapshot: &Value) -> Vec<String> {
    snapshot
        .get("prevIds")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn list<'v>(snapshot: &'v Value, field: &str) -> impl Iterator<Item = &'v Value> {
    snapshot
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// drizzle-kit's `upToV10`: format 10 has no `concurrently` on indexes. An
/// alter delta whose only field was `concurrently` changed no SQL, so it is
/// dropped.
fn up_to_v10(mut snapshot: Value) -> Value {
    if snapshot.get("version").and_then(Value::as_str) != Some("9") {
        return snapshot;
    }
    let is_index = |row: &Value| row.get("entityType").and_then(Value::as_str) == Some("indexes");
    if let Some(ddl) = snapshot.get_mut("ddl").and_then(Value::as_array_mut) {
        for row in ddl.iter_mut().filter(|row| is_index(row)) {
            if let Some(row) = row.as_object_mut() {
                row.remove("concurrently");
            }
        }
    }
    if let Some(deltas) = snapshot.get_mut("deltas").and_then(Value::as_array_mut) {
        deltas.retain_mut(|delta| match delta.get("op").and_then(Value::as_str) {
            Some("create") => {
                if let Some(row) = delta
                    .get_mut("row")
                    .filter(|row| is_index(row))
                    .and_then(Value::as_object_mut)
                {
                    row.remove("concurrently");
                }
                true
            }
            Some("alter") if entity_type_of_key(delta).as_deref() == Some("indexes") => {
                let Some(set) = delta.get_mut("set").and_then(Value::as_object_mut) else {
                    return true;
                };
                set.remove("concurrently");
                !set.is_empty()
            }
            _ => true,
        });
    }
    snapshot["version"] = Value::String("10".into());
    snapshot
}

fn entity_type_of_key(delta: &Value) -> Option<String> {
    let key = delta.get("key")?.as_str()?;
    Some(key.split_once('\0')?.0.to_string())
}

// =============================================================================
// Entity state
// =============================================================================

/// The entity types this crate reads, with drizzle-kit's identity fields.
/// The identity of an entity is the JSON array of these fields, and its key
/// is `<entityType>\0<identity>`.
fn identity_fields(entity_type: &str) -> Option<&'static [&'static str]> {
    Some(match entity_type {
        "schemas" | "roles" => &["name"],
        "tables" | "enums" | "indexes" | "sequences" | "views" => &["schema", "name"],
        "columns" | "fks" | "pks" | "uniques" | "checks" | "policies" => {
            &["schema", "table", "name"]
        }
        "privileges" => &["schema", "table", "grantor", "grantee", "type"],
        _ => return None,
    })
}

fn identity(entity_type: &str, row: &Row) -> Option<String> {
    let fields = identity_fields(entity_type)?;
    let values: Vec<Value> = fields
        .iter()
        .map(|field| row.get(*field).cloned().unwrap_or(Value::Null))
        .collect();
    Some(Value::Array(values).to_string())
}

/// Where an edge reads the name of the entity it points at.
enum Source {
    /// A scalar field of the row.
    Field(&'static str),
    /// The elements of a list field, or a field of each element (`pick`).
    /// Elements with a true `skip_when` field point at nothing.
    List {
        list: &'static str,
        pick: Option<&'static str>,
        skip_when: Option<&'static str>,
    },
}

/// A field of a row that names another entity: the entity of type `to`
/// whose identity fields (the first item of each `map` pair) hold the values
/// of the row's fields.
struct Edge {
    from: &'static str,
    to: &'static str,
    map: &'static [(&'static str, Source)],
    when: Option<fn(&Row) -> bool>,
}

const fn field(name: &'static str) -> Source {
    Source::Field(name)
}

const fn names(list: &'static str) -> Source {
    Source::List {
        list,
        pick: None,
        skip_when: None,
    }
}

fn names_a_user_type(row: &Row) -> bool {
    row.get("typeSchema")
        .and_then(Value::as_str)
        .is_some_and(|schema| !schema.is_empty() && schema != "pg_catalog")
}

/// drizzle-kit's `edges` of the `PostgreSQL` DDL.
static EDGES: &[Edge] = &[
    Edge {
        from: "tables",
        to: "schemas",
        map: &[("name", field("schema"))],
        when: None,
    },
    Edge {
        from: "enums",
        to: "schemas",
        map: &[("name", field("schema"))],
        when: None,
    },
    Edge {
        from: "sequences",
        to: "schemas",
        map: &[("name", field("schema"))],
        when: None,
    },
    Edge {
        from: "views",
        to: "schemas",
        map: &[("name", field("schema"))],
        when: None,
    },
    Edge {
        from: "checks",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "policies",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "policies",
        to: "roles",
        map: &[("name", names("roles"))],
        when: None,
    },
    Edge {
        from: "privileges",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "privileges",
        to: "roles",
        map: &[("name", field("grantee"))],
        when: None,
    },
    Edge {
        from: "privileges",
        to: "roles",
        map: &[("name", field("grantor"))],
        when: None,
    },
    Edge {
        from: "columns",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "columns",
        to: "enums",
        map: &[("schema", field("typeSchema")), ("name", field("type"))],
        when: Some(names_a_user_type),
    },
    Edge {
        from: "indexes",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "indexes",
        to: "columns",
        map: &[
            ("schema", field("schema")),
            ("table", field("table")),
            (
                "name",
                Source::List {
                    list: "columns",
                    pick: Some("value"),
                    skip_when: Some("isExpression"),
                },
            ),
        ],
        when: None,
    },
    Edge {
        from: "pks",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "pks",
        to: "columns",
        map: &[
            ("schema", field("schema")),
            ("table", field("table")),
            ("name", names("columns")),
        ],
        when: None,
    },
    Edge {
        from: "uniques",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "uniques",
        to: "columns",
        map: &[
            ("schema", field("schema")),
            ("table", field("table")),
            ("name", names("columns")),
        ],
        when: None,
    },
    Edge {
        from: "fks",
        to: "tables",
        map: &[("schema", field("schema")), ("name", field("table"))],
        when: None,
    },
    Edge {
        from: "fks",
        to: "columns",
        map: &[
            ("schema", field("schema")),
            ("table", field("table")),
            ("name", names("columns")),
        ],
        when: None,
    },
    Edge {
        from: "fks",
        to: "tables",
        map: &[("schema", field("schemaTo")), ("name", field("tableTo"))],
        when: None,
    },
    Edge {
        from: "fks",
        to: "columns",
        map: &[
            ("schema", field("schemaTo")),
            ("table", field("tableTo")),
            ("name", names("columnsTo")),
        ],
        when: None,
    },
];

impl Edge {
    fn scalars(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.map.iter().filter_map(|(target, source)| match source {
            Source::Field(field) => Some((*target, *field)),
            Source::List { .. } => None,
        })
    }

    fn list(&self) -> Option<(&'static str, &Source)> {
        self.map
            .iter()
            .find(|(_, source)| matches!(source, Source::List { .. }))
            .map(|(target, source)| (*target, source))
    }

    fn applies_to(&self, row: &Row) -> bool {
        self.when.is_none_or(|when| when(row))
    }

    /// The keys of the entities `row` points at through this edge.
    fn targets(&self, row: &Row) -> Vec<String> {
        if !self.applies_to(row) {
            return Vec::new();
        }
        let mut target = Row::new();
        for (target_field, source_field) in self.scalars() {
            target.insert(target_field.into(), get(row, source_field));
        }
        let Some((
            target_field,
            Source::List {
                list,
                pick,
                skip_when,
            },
        )) = self.list()
        else {
            return identity(self.to, &target)
                .map(|id| vec![qualified(self.to, &id)])
                .unwrap_or_default();
        };
        let Some(elements) = row.get(*list).and_then(Value::as_array) else {
            return Vec::new();
        };
        elements
            .iter()
            .filter(|element| !skip_when.is_some_and(|skip| is_truthy(element.get(skip))))
            .filter_map(|element| {
                let name = match pick {
                    Some(pick) => element.get(*pick)?,
                    None => element,
                };
                name.as_str()?;
                let mut target = target.clone();
                target.insert(target_field.into(), name.clone());
                identity(self.to, &target).map(|id| qualified(self.to, &id))
            })
            .collect()
    }

    /// The fields that point `row` at `to` instead of `from`, or `None` when
    /// `row` does not point at `from` through this edge.
    fn relocate(&self, row: &Row, from: &Row, to: &Row) -> Option<Row> {
        if !self.applies_to(row) {
            return None;
        }
        if self
            .scalars()
            .any(|(target_field, source_field)| get(row, source_field) != get(from, target_field))
        {
            return None;
        }
        let mut patch = Row::new();
        for (target_field, source_field) in self.scalars() {
            patch.insert(source_field.into(), get(to, target_field));
        }
        let Some((
            target_field,
            Source::List {
                list,
                pick,
                skip_when,
            },
        )) = self.list()
        else {
            return Some(patch);
        };
        let elements = row.get(*list)?.as_array()?;
        let old_name = get(from, target_field);
        let new_name = get(to, target_field);
        let mut changed = false;
        let next: Vec<Value> = elements
            .iter()
            .map(|element| {
                if skip_when.is_some_and(|skip| is_truthy(element.get(skip))) {
                    return element.clone();
                }
                let name = match pick {
                    Some(pick) => element.get(*pick).cloned().unwrap_or(Value::Null),
                    None => element.clone(),
                };
                if name != old_name {
                    return element.clone();
                }
                changed = true;
                match (pick, element) {
                    (Some(pick), Value::Object(object)) => {
                        let mut object = object.clone();
                        object.insert((*pick).into(), new_name.clone());
                        Value::Object(object)
                    }
                    _ => new_name.clone(),
                }
            })
            .collect();
        if !changed {
            return None;
        }
        patch.insert((*list).into(), Value::Array(next));
        Some(patch)
    }
}

fn get(row: &Row, field: &str) -> Value {
    row.get(field).cloned().unwrap_or(Value::Null)
}

fn is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn qualified(entity_type: &str, identity: &str) -> String {
    format!("{entity_type}\0{identity}")
}

/// The entities of a schema state with their keys, in creation order.
#[derive(Default, Clone)]
struct State {
    rows: Vec<(String, Row)>,
}

impl State {
    fn key_of(row: &Row) -> io::Result<String> {
        let entity_type = row
            .get("entityType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let identity = identity(entity_type, row).ok_or_else(|| {
            invalid(format!(
                "drizzle-rs does not support \"{entity_type}\" entities of drizzle-kit snapshots"
            ))
        })?;
        Ok(qualified(entity_type, &identity))
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.rows.iter().position(|(row_key, _)| row_key == key)
    }

    fn apply(&mut self, snapshot: &Value) -> io::Result<()> {
        for delta in list(snapshot, "deltas") {
            let key = || {
                delta
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("a delta has no \"key\""))
            };
            match delta.get("op").and_then(Value::as_str) {
                Some("create") => {
                    let row = delta.get("row").unwrap_or(&Value::Null);
                    self.create(row, snapshot)?;
                }
                Some("drop") => {
                    if let Some(index) = self.position(key()?) {
                        self.rows.remove(index);
                    }
                }
                Some(op @ ("alter" | "rename")) => {
                    let set = delta
                        .get("set")
                        .and_then(Value::as_object)
                        .ok_or_else(|| invalid(format!("an {op} delta has no \"set\"")))?;
                    self.update(key()?, set, op)
                        .map_err(|e| collision(e, snapshot))?;
                }
                other => {
                    return Err(invalid(format!(
                        "snapshot {} has a delta with an unknown op {other:?}",
                        id_of(snapshot)
                    )));
                }
            }
        }
        Ok(())
    }

    /// Adds `row`. A create of an equal entity does nothing; another entity
    /// under the same key is a collision.
    fn create(&mut self, row: &Value, snapshot: &Value) -> io::Result<()> {
        let row = row.as_object().ok_or_else(|| {
            invalid(format!(
                "snapshot {} has a row that is not an object",
                id_of(snapshot)
            ))
        })?;
        let key = Self::key_of(row)?;
        match self.position(&key) {
            None => self.rows.push((key, row.clone())),
            Some(index) => {
                let stored = &self.rows[index].1;
                let equal = stored
                    .keys()
                    .chain(row.keys())
                    .all(|field| get(stored, field) == get(row, field));
                if !equal {
                    return Err(collision(
                        invalid(format!(
                            "The create delta adds {}, and another entity with other values \
                             already has this key.",
                            describe(&key)
                        )),
                        snapshot,
                    ));
                }
            }
        }
        Ok(())
    }

    /// Sets the fields of the entity under `key`, and moves the entities
    /// that point at it when its key changes. A missing entity does nothing.
    fn update(&mut self, key: &str, set: &Row, op: &str) -> io::Result<()> {
        let Some(index) = self.position(key) else {
            return Ok(());
        };
        let before = self.rows.clone();
        let old_row = self.rows[index].1.clone();
        for (field, value) in set {
            self.rows[index].1.insert(field.clone(), value.clone());
        }
        let new_key = Self::key_of(&self.rows[index].1)?;
        if new_key == key {
            return Ok(());
        }
        self.rows[index].0.clone_from(&new_key);

        // Which rows point at which keys, read before any dependent moves.
        let mut dependents: HashMap<String, Vec<(usize, &Edge)>> = HashMap::new();
        for (row_index, (_, row)) in self.rows.iter().enumerate() {
            let entity_type = row
                .get("entityType")
                .and_then(Value::as_str)
                .unwrap_or_default();
            for edge in EDGES.iter().filter(|edge| edge.from == entity_type) {
                for target in edge.targets(row) {
                    dependents
                        .entry(target)
                        .or_default()
                        .push((row_index, edge));
                }
            }
        }

        let mut visited: HashSet<String> = HashSet::from([key.to_string()]);
        let mut queue = vec![(key.to_string(), old_row, self.rows[index].1.clone())];
        let mut next = 0;
        while let Some((old_key, from, to)) = queue.get(next).cloned() {
            next += 1;
            for &(row_index, edge) in dependents.get(&old_key).into_iter().flatten() {
                let (dependent_key, dependent) = &mut self.rows[row_index];
                let Some(patch) = edge.relocate(dependent, &from, &to) else {
                    continue;
                };
                let dependent_old = dependent.clone();
                dependent.extend(patch);
                let moved_key = Self::key_of(dependent)?;
                if moved_key != *dependent_key {
                    let old_key = std::mem::replace(dependent_key, moved_key);
                    if visited.insert(old_key.clone()) {
                        queue.push((old_key, dependent_old, dependent.clone()));
                    }
                }
            }
        }

        let mut held = HashSet::new();
        let taken = self
            .rows
            .iter()
            .find(|(row_key, _)| !held.insert(row_key))
            .map(|(row_key, _)| describe(row_key));
        if let Some(taken) = taken {
            self.rows = before;
            return Err(invalid(format!(
                "The {op} delta moves {} to {}, and another entity already has the key {taken}.",
                describe(key),
                describe(&new_key),
            )));
        }
        Ok(())
    }
}

fn id_of(snapshot: &Value) -> &str {
    snapshot.get("id").and_then(Value::as_str).unwrap_or("?")
}

/// `<entityType> <identity>` for messages.
fn describe(key: &str) -> String {
    key.replacen('\0', " ", 1)
}

fn collision(error: io::Error, snapshot: &Value) -> io::Error {
    invalid(format!(
        "{error} Two migrations gave one name to two different entities (snapshot {}).",
        id_of(snapshot)
    ))
}

// =============================================================================
// Writing
// =============================================================================

/// The snapshot format this crate writes for `PostgreSQL`.
pub(crate) const WRITE_VERSION: &str = "10";

/// How a field of drizzle-kit's DDL takes a missing value.
enum Kind {
    /// Nullable: a missing value is `null`.
    Nullable,
    /// Required, with drizzle-kit's default for a missing value.
    Required(&'static str),
    /// A nested object, or `null`.
    Object(&'static [(&'static str, Kind)]),
    /// A list of nested objects.
    Objects(&'static [(&'static str, Kind)]),
}

use Kind::{Nullable, Object, Objects, Required};

const OPCLASS: &[(&str, Kind)] = &[("name", Required("\"\"")), ("default", Required("false"))];

const INDEX_COLUMN: &[(&str, Kind)] = &[
    ("value", Required("\"\"")),
    ("isExpression", Required("false")),
    ("asc", Required("true")),
    ("nullsFirst", Required("false")),
    ("opclass", Object(OPCLASS)),
];

const GENERATED: &[(&str, Kind)] = &[("type", Required("\"stored\"")), ("as", Required("\"\""))];

const IDENTITY: &[(&str, Kind)] = &[
    ("name", Required("\"\"")),
    ("type", Required("\"always\"")),
    ("increment", Nullable),
    ("minValue", Nullable),
    ("maxValue", Nullable),
    ("startWith", Nullable),
    ("cache", Nullable),
    ("cycle", Nullable),
];

const VIEW_WITH: &[(&str, Kind)] = &[
    ("checkOption", Nullable),
    ("securityBarrier", Nullable),
    ("securityInvoker", Nullable),
    ("fillfactor", Nullable),
    ("toastTupleTarget", Nullable),
    ("parallelWorkers", Nullable),
    ("autovacuumEnabled", Nullable),
    ("vacuumIndexCleanup", Nullable),
    ("vacuumTruncate", Nullable),
    ("autovacuumVacuumThreshold", Nullable),
    ("autovacuumVacuumScaleFactor", Nullable),
    ("autovacuumVacuumCostDelay", Nullable),
    ("autovacuumVacuumCostLimit", Nullable),
    ("autovacuumFreezeMinAge", Nullable),
    ("autovacuumFreezeMaxAge", Nullable),
    ("autovacuumFreezeTableAge", Nullable),
    ("autovacuumMultixactFreezeMinAge", Nullable),
    ("autovacuumMultixactFreezeMaxAge", Nullable),
    ("autovacuumMultixactFreezeTableAge", Nullable),
    ("logAutovacuumMinDuration", Nullable),
    ("userCatalogTable", Nullable),
];

/// drizzle-kit's fields of each entity type (`createDDL` in
/// `dialects/postgres/ddl.ts`), which its format 10 validator requires,
/// every one present.
fn definition(entity_type: &str) -> Option<&'static [(&'static str, Kind)]> {
    Some(match entity_type {
        "schemas" => &[("name", Required("\"\""))],
        "tables" => &[
            ("schema", Required("\"public\"")),
            ("name", Required("\"\"")),
            ("isRlsEnabled", Required("false")),
        ],
        "enums" => &[
            ("schema", Required("\"public\"")),
            ("name", Required("\"\"")),
            ("values", Required("[]")),
        ],
        "columns" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("type", Required("\"\"")),
            ("typeSchema", Nullable),
            ("notNull", Required("false")),
            ("dimensions", Required("0")),
            ("default", Nullable),
            ("generated", Object(GENERATED)),
            ("identity", Object(IDENTITY)),
        ],
        "indexes" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("nameExplicit", Required("false")),
            ("columns", Objects(INDEX_COLUMN)),
            ("isUnique", Required("false")),
            ("where", Nullable),
            ("with", Required("\"\"")),
            ("method", Required("\"btree\"")),
        ],
        "fks" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("nameExplicit", Required("false")),
            ("columns", Required("[]")),
            ("schemaTo", Required("\"public\"")),
            ("tableTo", Required("\"\"")),
            ("columnsTo", Required("[]")),
            ("onUpdate", Nullable),
            ("onDelete", Nullable),
        ],
        "pks" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("columns", Required("[]")),
            ("nameExplicit", Required("false")),
        ],
        "uniques" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("nameExplicit", Required("false")),
            ("columns", Required("[]")),
            ("nullsNotDistinct", Required("false")),
        ],
        "checks" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("value", Required("\"\"")),
        ],
        "sequences" => &[
            ("schema", Required("\"public\"")),
            ("name", Required("\"\"")),
            ("incrementBy", Nullable),
            ("minValue", Nullable),
            ("maxValue", Nullable),
            ("startWith", Nullable),
            ("cacheSize", Nullable),
            ("cycle", Nullable),
        ],
        "roles" => &[
            ("name", Required("\"\"")),
            ("superuser", Nullable),
            ("createDb", Nullable),
            ("createRole", Nullable),
            ("inherit", Nullable),
            ("canLogin", Nullable),
            ("replication", Nullable),
            ("bypassRls", Nullable),
            ("connLimit", Nullable),
            ("password", Nullable),
            ("validUntil", Nullable),
        ],
        "privileges" => &[
            ("grantor", Required("\"\"")),
            ("grantee", Required("\"\"")),
            ("schema", Required("\"\"")),
            ("table", Required("\"\"")),
            ("type", Required("\"ALL\"")),
            ("isGrantable", Required("false")),
        ],
        "policies" => &[
            ("schema", Required("\"public\"")),
            ("table", Required("\"\"")),
            ("name", Required("\"\"")),
            ("as", Required("\"PERMISSIVE\"")),
            ("for", Required("\"ALL\"")),
            ("roles", Required("[\"public\"]")),
            ("using", Nullable),
            ("withCheck", Nullable),
        ],
        "views" => &[
            ("schema", Required("\"public\"")),
            ("name", Required("\"\"")),
            ("definition", Nullable),
            ("with", Object(VIEW_WITH)),
            ("withNoData", Nullable),
            ("using", Nullable),
            ("tablespace", Nullable),
            ("materialized", Required("false")),
        ],
        _ => return None,
    })
}

/// Whether a value of a field drizzle-kit does not have is worth keeping:
/// a drizzle-rs feature in use (a comment, `UNLOGGED`, ...), not its unset
/// default.
fn is_set(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        Value::Number(_) | Value::Bool(true) => true,
    }
}

/// `row` with exactly drizzle-kit's fields of its entity type, missing ones
/// filled as drizzle-kit fills them. drizzle-rs's own fields stay only when
/// set, so a schema drizzle-orm can express stays readable by drizzle-kit.
fn project(fields: &[(&str, Kind)], row: &Row) -> Row {
    let mut out = Row::new();
    for (field, kind) in fields {
        let value = row.get(*field).cloned().unwrap_or(Value::Null);
        let value = match (kind, value) {
            (Nullable, value) => value,
            (Required(default), Value::Null) => {
                serde_json::from_str(default).expect("a JSON default")
            }
            (Required(_), value) => value,
            (Object(nested), Value::Object(object)) => Value::Object(project(nested, &object)),
            (Object(_), _) => Value::Null,
            (Objects(nested), Value::Array(items)) => Value::Array(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Object(object) => Value::Object(project(nested, object)),
                        other => other.clone(),
                    })
                    .collect(),
            ),
            (Objects(_), _) => Value::Array(Vec::new()),
        };
        out.insert((*field).to_string(), value);
    }
    for (field, value) in row {
        // Format 10 dropped `concurrently` from indexes: it changes how the
        // SQL runs, not the schema. A pulled column's position only orders
        // the generated code.
        let dropped = matches!(
            field.as_str(),
            "entityType" | "concurrently" | "ordinalPosition"
        );
        if !dropped && !out.contains_key(field) && is_set(value) {
            out.insert(field.clone(), value.clone());
        }
    }
    out
}

/// The rows of `snapshot` as drizzle-kit's format 10 stores them, listed by
/// entity type like drizzle-kit lists them.
pub(crate) fn kit_rows(snapshot: &PostgresSnapshot) -> io::Result<Vec<Row>> {
    let mut rows = Vec::with_capacity(snapshot.ddl.len());
    for entity in &snapshot.ddl {
        let Value::Object(row) =
            serde_json::to_value(entity).map_err(|e| invalid(e.to_string()))?
        else {
            continue;
        };
        let entity_type = row
            .get("entityType")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let fields = definition(&entity_type).ok_or_else(|| {
            invalid(format!(
                "drizzle-kit snapshots have no \"{entity_type}\" entities"
            ))
        })?;
        let mut projected = project(fields, &row);
        // drizzle-kit's identity sequence lives in its column's schema.
        if let Some(Value::Object(identity)) = projected.get_mut("identity")
            && identity.get("schema") == row.get("schema")
        {
            identity.remove("schema");
        }
        projected.insert("entityType".into(), Value::String(entity_type));
        rows.push(projected);
    }
    rows.sort_by_key(|row| {
        let entity_type = row.get("entityType").and_then(Value::as_str);
        ENTITY_TYPES
            .iter()
            .position(|known| Some(*known) == entity_type)
    });
    Ok(rows)
}

/// The format 10 document of the snapshot `current`, the state after a new
/// migration in `out_dir` whose statements have `footprints`.
///
/// With no parents (`prevIds` is the origin), it is a base snapshot holding
/// the whole state. Otherwise it is a diff snapshot whose deltas turn the
/// parents' state, as drizzle-kit reconstructs it, into `current`:
/// `renames` (rename deltas, applied in order), then a drop, create or
/// alter for each entity that still differs.
///
/// # Errors
///
/// Returns an [`io::Error`] when the folder holds a `PostgreSQL` snapshot of
/// an older format (run `drizzle up`), a parent does not reconstruct, or
/// the deltas do not give `current` (a bug).
pub(crate) fn kit_document(
    out_dir: &Path,
    current: &PostgresSnapshot,
    renames: &[Value],
    footprints: &[Footprint],
) -> io::Result<Value> {
    if is_base(current) {
        return base_document(current, footprints);
    }
    let (order, snapshots) = folder_snapshots(out_dir)?;
    diff_document(&order, &snapshots, current, renames, Some(footprints))
}

fn is_base(snapshot: &PostgresSnapshot) -> bool {
    snapshot.prev_ids.iter().all(|id| id == ORIGIN_UUID)
}

fn base_document(current: &PostgresSnapshot, footprints: &[Footprint]) -> io::Result<Value> {
    Ok(serde_json::json!({
        "type": "base",
        "version": WRITE_VERSION,
        "dialect": "postgres",
        "id": current.id,
        "prevIds": [ORIGIN_UUID],
        "footprints": serde_json::to_value(footprints).map_err(|e| invalid(e.to_string()))?,
        "ddl": kit_rows(current)?,
    }))
}

/// The diff document of `current` among `snapshots` (format 9 and 10, in
/// folder order, with their ids in `order`). Without `footprints`, they are
/// the footprints of the statements from the parents' state to `current`.
fn diff_document(
    order: &[String],
    snapshots: &[Value],
    current: &PostgresSnapshot,
    renames: &[Value],
    footprints: Option<&[Footprint]>,
) -> io::Result<Value> {
    let rows = kit_rows(current)?;
    let mut parents: Vec<String> = current
        .prev_ids
        .iter()
        .filter(|id| id.as_str() != ORIGIN_UUID)
        .cloned()
        .collect();
    // drizzle-kit's first parent is the leaf with the newest folder name.
    parents.sort_by_key(|id| std::cmp::Reverse(order.iter().position(|known| known == id)));
    let history = History::new(snapshots)?;
    let mut states = HashMap::new();
    let mut state = history.reconstruct(&parents[0], &mut states)?;
    if parents.len() > 1 {
        history.apply_other_parents(&mut state, &parents)?;
    }
    let footprints = match footprints {
        Some(footprints) => footprints.to_vec(),
        None => {
            let start: PostgresSnapshot = serde_json::from_value(full_snapshot(
                &serde_json::json!({ "id": "", "prevIds": [] }),
                state.clone(),
            ))
            .map_err(|e| invalid(e.to_string()))?;
            footprints_between(&start, current)
        }
    };

    let mut deltas: Vec<Value> = renames.to_vec();
    let mut renamed = state.clone();
    renamed.apply(&serde_json::json!({ "id": current.id, "deltas": renames }))?;
    deltas.extend(state_deltas(&renamed, &rows)?);

    // The deltas must give exactly `current` back.
    state.apply(&serde_json::json!({ "id": current.id, "deltas": deltas }))?;
    let reconstructed: HashMap<String, Row> = state.rows.into_iter().collect();
    let expected = keyed(&rows)?;
    if reconstructed.len() != expected.len()
        || expected.iter().any(|(key, row)| {
            reconstructed
                .get(key)
                .is_none_or(|stored| !same_row(stored, row))
        })
    {
        return Err(invalid(format!(
            "the deltas of snapshot {} do not reconstruct its schema; please report this",
            current.id
        )));
    }

    Ok(serde_json::json!({
        "type": "diff",
        "version": WRITE_VERSION,
        "dialect": "postgres",
        "id": current.id,
        "prevIds": parents,
        "footprints": serde_json::to_value(footprints).map_err(|e| invalid(e.to_string()))?,
        "deltas": deltas,
    }))
}

/// The footprints of the statements that turn `prev` into `current`, no
/// renames guessed.
fn footprints_between(prev: &PostgresSnapshot, current: &PostgresSnapshot) -> Vec<Footprint> {
    let prev = super::PostgresDDL::from_entities(prev.ddl.clone());
    let current = super::PostgresDDL::from_entities(current.ddl.clone());
    super::diff::compute_migration_with_inference(&prev, &current, false).footprints
}

/// drizzle-kit's `up` for the `PostgreSQL` snapshots of one migrations
/// folder, in folder-name order: each becomes a format 10 document. A full
/// snapshot (format 8, after [`upgrade_to_latest`](crate::upgrade::upgrade_to_latest))
/// becomes a base snapshot when it follows the origin, otherwise a diff
/// snapshot of the changes from its parents, with the footprints of the
/// statements that make them. Format 9 becomes 10; format 10 stays.
///
/// # Errors
///
/// Returns an [`io::Error`] when a snapshot does not parse, names a parent
/// that no earlier snapshot is, or does not reconstruct.
pub fn upgrade_folder_to_v10(snapshots: Vec<Value>) -> io::Result<Vec<Value>> {
    let mut order: Vec<String> = Vec::with_capacity(snapshots.len());
    let mut done: Vec<Value> = Vec::with_capacity(snapshots.len());
    for json in snapshots {
        let document = if is_delta_snapshot(&json) {
            up_to_v10(json)
        } else {
            check_version(&json).map_err(invalid)?;
            let current: PostgresSnapshot =
                serde_json::from_value(json).map_err(|e| invalid(e.to_string()))?;
            if is_base(&current) {
                let empty = PostgresSnapshot::new();
                base_document(&current, &footprints_between(&empty, &current))?
            } else {
                diff_document(&order, &done, &current, &[], None)?
            }
        };
        order.push(id_of(&document).to_string());
        done.push(document);
    }
    Ok(done)
}

/// The ids of the folder's snapshots in folder-name order, and the format
/// 9 and 10 ones. An older `PostgreSQL` snapshot is an error: the folder
/// needs `drizzle up` first, as drizzle-kit asks.
fn folder_snapshots(out_dir: &Path) -> io::Result<(Vec<String>, Vec<Value>)> {
    let mut folders = Vec::new();
    if out_dir.is_dir() {
        for entry in std::fs::read_dir(out_dir)? {
            let entry = entry?;
            let path = entry.path().join("snapshot.json");
            let name = entry.file_name();
            let hidden = name.to_string_lossy().starts_with('.') || name == "meta";
            if entry.file_type()?.is_dir() && !hidden && path.is_file() {
                folders.push((name, path));
            }
        }
    }
    folders.sort();
    let mut order = Vec::new();
    let mut snapshots = Vec::new();
    for (_, path) in folders {
        let json: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)
            .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
        if !is_delta_snapshot(&json) {
            check_version(&json).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
            return Err(invalid(format!(
                "{} is a snapshot of an older format; run `drizzle up` to upgrade the \
                 migrations folder to format {WRITE_VERSION} first",
                path.display()
            )));
        }
        order.push(id_of(&json).to_string());
        snapshots.push(json);
    }
    Ok((order, snapshots))
}

/// Fails, asking for `drizzle up`, when the migrations folder `out_dir` holds
/// a `PostgreSQL` snapshot older than format 9, which a new format 10
/// snapshot cannot follow.
pub(crate) fn check_folder_writable(out_dir: &Path) -> io::Result<()> {
    folder_snapshots(out_dir).map(drop)
}

fn keyed(rows: &[Row]) -> io::Result<HashMap<String, Row>> {
    rows.iter()
        .map(|row| Ok((State::key_of(row)?, row.clone())))
        .collect()
}

/// Whether two rows hold the same values, a missing field counting as
/// `null`.
fn same_row(a: &Row, b: &Row) -> bool {
    a.keys()
        .chain(b.keys())
        .all(|field| get(a, field) == get(b, field))
}

/// The drop, create and alter deltas that turn `state` into `rows`, by entity
/// type in drizzle-kit's order.
fn state_deltas(state: &State, rows: &[Row]) -> io::Result<Vec<Value>> {
    let before: HashMap<&str, &Row> = state
        .rows
        .iter()
        .map(|(key, row)| (key.as_str(), row))
        .collect();
    let after = keyed(rows)?;
    let mut deltas = Vec::new();
    for entity_type in ENTITY_TYPES {
        let of_type = |key: &str| key.split_once('\0').is_some_and(|(t, _)| t == entity_type);
        for (key, _) in state.rows.iter().filter(|(key, _)| of_type(key)) {
            if !after.contains_key(key) {
                deltas.push(serde_json::json!({ "op": "drop", "key": key }));
            }
        }
        for row in rows {
            let key = State::key_of(row)?;
            if !of_type(&key) {
                continue;
            }
            match before.get(key.as_str()) {
                None => deltas.push(serde_json::json!({ "op": "create", "row": row })),
                Some(stored) => {
                    let set: Row = stored
                        .keys()
                        .chain(row.keys())
                        .filter(|field| field.as_str() != "entityType")
                        .filter(|field| get(stored, field) != get(row, field))
                        .map(|field| (field.clone(), get(row, field)))
                        .collect();
                    if !set.is_empty() {
                        deltas.push(serde_json::json!({ "op": "alter", "key": key, "set": set }));
                    }
                }
            }
        }
    }
    Ok(deltas)
}

/// A rename delta: the entity `entity_type` identified by `identity` gets
/// the field values `set`.
pub(crate) fn rename_delta(entity_type: &str, identity: &[&str], set: Row) -> Value {
    let identity = Value::Array(
        identity
            .iter()
            .map(|part| Value::String((*part).to_string()))
            .collect(),
    );
    serde_json::json!({
        "op": "rename",
        "key": qualified(entity_type, &identity.to_string()),
        "set": set,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base(id: &str, ddl: Value) -> Value {
        json!({
            "type": "base", "version": "10", "dialect": "postgres", "id": id,
            "prevIds": [ORIGIN_UUID], "footprints": [], "ddl": ddl,
        })
    }

    fn diff(id: &str, prev_ids: &[&str], deltas: Value) -> Value {
        json!({
            "type": "diff", "version": "10", "dialect": "postgres", "id": id,
            "prevIds": prev_ids, "footprints": [], "deltas": deltas,
        })
    }

    fn table(name: &str) -> Value {
        json!({"entityType": "tables", "schema": "public", "name": name, "isRlsEnabled": false})
    }

    fn column(table: &str, name: &str) -> Value {
        json!({
            "entityType": "columns", "schema": "public", "table": table, "name": name,
            "type": "integer", "typeSchema": null, "notNull": false, "dimensions": 0,
            "default": null, "generated": null, "identity": null,
        })
    }

    fn names_of(snapshot: &Value, entity_type: &str) -> Vec<String> {
        let mut names: Vec<String> = snapshot["ddl"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["entityType"] == entity_type)
            .map(|row| match row.get("table").and_then(Value::as_str) {
                Some(table) => format!("{table}.{}", row["name"].as_str().unwrap()),
                None => row["name"].as_str().unwrap().to_string(),
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_table_rename_moves_its_columns_and_their_index() {
        let index = json!({
            "entityType": "indexes", "schema": "public", "table": "users", "name": "users_name_idx",
            "columns": [{"value": "name", "isExpression": false}], "concurrently": true,
        });
        let snapshots = vec![
            json!({
                "type": "base", "version": "9", "dialect": "postgres", "id": "a",
                "prevIds": [ORIGIN_UUID], "footprints": [],
                "ddl": [table("users"), column("users", "name"), index],
            }),
            diff(
                "b",
                &["a"],
                json!([
                    {"op": "rename", "key": "tables\u{0}[\"public\",\"users\"]", "set": {"name": "accounts"}},
                    {"op": "rename", "key": "columns\u{0}[\"public\",\"accounts\",\"name\"]", "set": {"name": "full_name"}},
                ]),
            ),
        ];

        let full = to_full_snapshots(snapshots).expect("reconstructs");

        let last = &full[1];
        assert_eq!(last["version"], POSTGRES_SNAPSHOT_VERSION);
        assert_eq!(names_of(last, "columns"), ["accounts.full_name"]);
        let index = last["ddl"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["entityType"] == "indexes")
            .unwrap();
        assert_eq!(index["table"], "accounts");
        assert_eq!(index["columns"][0]["value"], "full_name");
        assert!(
            index.get("concurrently").is_none(),
            "format 10 drops concurrently"
        );
    }

    #[test]
    fn a_merge_applies_the_other_branch() {
        let snapshots = vec![
            base("a", json!([table("users")])),
            diff(
                "b",
                &["a"],
                json!([{"op": "create", "row": column("users", "left")}]),
            ),
            diff(
                "c",
                &["a"],
                json!([{"op": "create", "row": table("posts")}]),
            ),
            diff(
                "d",
                &["c", "b"],
                json!([{"op": "drop", "key": "columns\u{0}[\"public\",\"users\",\"left\"]"}]),
            ),
        ];

        let full = to_full_snapshots(snapshots).expect("reconstructs");

        assert_eq!(names_of(&full[1], "tables"), ["users"]);
        assert_eq!(names_of(&full[3], "tables"), ["posts", "users"]);
        assert!(names_of(&full[3], "columns").is_empty());
    }

    #[test]
    fn a_rename_onto_a_taken_key_is_an_error() {
        let snapshots = vec![
            base("a", json!([table("users"), table("accounts")])),
            diff(
                "b",
                &["a"],
                json!([{"op": "rename", "key": "tables\u{0}[\"public\",\"users\"]", "set": {"name": "accounts"}}]),
            ),
        ];

        let error = to_full_snapshots(snapshots).expect_err("collision");

        assert!(
            error
                .to_string()
                .contains("another entity already has the key"),
            "{error}"
        );
    }

    #[test]
    fn a_diff_without_a_base_is_an_error() {
        let snapshots = vec![diff("b", &[ORIGIN_UUID], json!([]))];

        let error = to_full_snapshots(snapshots).expect_err("no base");

        assert!(
            error.to_string().contains("does not reach a base snapshot"),
            "{error}"
        );
    }

    #[test]
    fn unsupported_entities_are_an_error() {
        let procedure = json!({
            "entityType": "procedures", "schema": "public", "name": "f",
            "params": "", "body": "", "language": "sql",
        });

        let error = to_full_snapshots(vec![base("a", json!([procedure]))]).expect_err("procedures");

        assert!(error.to_string().contains("\"procedures\""), "{error}");
    }

    /// A full snapshot, as drizzle-rs keeps them in memory.
    fn full(id: &str, prev_ids: &[&str], ddl: Value) -> PostgresSnapshot {
        let mut json = json!({
            "version": POSTGRES_SNAPSHOT_VERSION, "dialect": "postgresql", "id": id,
            "prevIds": prev_ids, "ddl": ddl, "renames": [],
        });
        crate::upgrade::patch_postgres_required_nulls(&mut json);
        serde_json::from_value(json).expect("a snapshot")
    }

    fn keys(row: &Row) -> Vec<&str> {
        let mut keys: Vec<&str> = row.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    /// drizzle-kit validates that a row has every field of its entity type
    /// and nothing else, so each is written, `null` when unset.
    #[test]
    fn written_rows_have_drizzle_kits_fields() {
        let snapshot = full(
            "a",
            &[ORIGIN_UUID],
            json!([
                {"entityType": "tables", "schema": "public", "name": "users", "isUnlogged": true},
                {
                    "entityType": "columns", "schema": "public", "table": "users", "name": "id",
                    "type": "integer", "notNull": true, "ordinalPosition": 1,
                    "identity": {"name": "users_id_seq", "schema": "public", "type": "always"},
                },
                {
                    "entityType": "indexes", "schema": "public", "table": "users",
                    "name": "users_id_idx", "concurrently": true,
                    "columns": [{"value": "id", "isExpression": false}],
                },
            ]),
        );

        let rows = kit_rows(&snapshot).expect("projects");

        let [table, column, index] = rows.as_slice() else {
            panic!("three rows: {rows:?}");
        };
        // A drizzle-rs feature in use stays.
        assert_eq!(
            keys(table),
            ["entityType", "isRlsEnabled", "isUnlogged", "name", "schema"]
        );
        assert_eq!(
            keys(column),
            [
                "default",
                "dimensions",
                "entityType",
                "generated",
                "identity",
                "name",
                "notNull",
                "schema",
                "table",
                "type",
                "typeSchema",
            ]
        );
        let identity = column["identity"].as_object().expect("an identity");
        assert_eq!(
            keys(identity),
            [
                "cache",
                "cycle",
                "increment",
                "maxValue",
                "minValue",
                "name",
                "startWith",
                "type"
            ]
        );
        assert_eq!(
            keys(index),
            [
                "columns",
                "entityType",
                "isUnique",
                "method",
                "name",
                "nameExplicit",
                "schema",
                "table",
                "where",
                "with",
            ]
        );
        assert_eq!(
            index["columns"],
            json!([{"value": "id", "isExpression": false, "asc": true, "nullsFirst": false, "opclass": null}])
        );
    }

    /// `drizzle up`: a chain of full snapshots becomes a base snapshot and
    /// diff snapshots that reconstruct the same states, merges included.
    #[test]
    fn upgraded_snapshots_reconstruct_the_same_states() {
        let users = json!({"entityType": "tables", "schema": "public", "name": "users"});
        let posts = json!({"entityType": "tables", "schema": "public", "name": "posts"});
        let tags = json!({"entityType": "tables", "schema": "public", "name": "tags"});
        let chain = [
            full("a", &[ORIGIN_UUID], json!([users, column("users", "id")])),
            full("b", &["a"], json!([users, column("users", "id"), posts])),
            full("c", &["a"], json!([users, column("users", "name"), tags])),
            full(
                "d",
                &["b", "c"],
                json!([
                    users,
                    column("users", "name"),
                    posts,
                    tags,
                    column("tags", "id")
                ]),
            ),
        ];
        let json: Vec<Value> = chain
            .iter()
            .map(|snapshot| serde_json::to_value(snapshot).unwrap())
            .collect();

        let upgraded = upgrade_folder_to_v10(json).expect("upgrades");

        assert_eq!(upgraded[0]["type"], "base");
        assert!(upgraded[1..].iter().all(|doc| doc["type"] == "diff"));
        // The newest leaf is the merge's first parent, as drizzle-kit has it.
        assert_eq!(upgraded[3]["prevIds"], json!(["c", "b"]));
        assert!(!upgraded[1]["footprints"].as_array().unwrap().is_empty());
        for (snapshot, original) in to_full_snapshots(upgraded.clone())
            .expect("reconstructs")
            .iter()
            .zip(&chain)
        {
            let read: PostgresSnapshot = serde_json::from_value(snapshot.clone()).unwrap();
            assert_eq!(
                keyed(&kit_rows(&read).unwrap()).unwrap(),
                keyed(&kit_rows(original).unwrap()).unwrap()
            );
        }
        // Upgrading again changes nothing.
        assert_eq!(upgrade_folder_to_v10(upgraded.clone()).unwrap(), upgraded);
    }

    /// `generate` with rename hints writes rename deltas, which drizzle-kit
    /// applies to the entities that point at the renamed one.
    #[test]
    fn generated_snapshots_store_renames_as_rename_deltas() {
        use crate::{Snapshot, TableRenameHint};

        let dir = tempfile::tempdir().unwrap();
        let first = full(
            "a",
            &[ORIGIN_UUID],
            json!([table("users"), column("users", "id")]),
        );
        let renamed = full(
            "b",
            &[],
            json!([table("accounts"), column("accounts", "id")]),
        );

        let empty = Snapshot::empty(drizzle_types::Dialect::PostgreSQL);
        let plan = crate::diff(&empty, &Snapshot::Postgres(first.clone())).unwrap();
        plan.save_snapshot(dir.path(), &dir.path().join("1_init"))
            .unwrap();
        let mut options = crate::DiffOptions::default();
        options.renames.table_renames.push(TableRenameHint {
            schema: None,
            from: "users".into(),
            to: "accounts".into(),
        });
        let plan = crate::diff_with(
            &Snapshot::Postgres(reconstruct_folder(dir.path(), &first.id).unwrap()),
            &Snapshot::Postgres(renamed.clone()),
            &options,
        )
        .unwrap();
        plan.save_snapshot(dir.path(), &dir.path().join("2_rename"))
            .unwrap();

        let written: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("2_rename/snapshot.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(written["type"], "diff");
        assert_eq!(
            written["deltas"],
            json!([{"op": "rename", "key": "tables\u{0}[\"public\",\"users\"]", "set": {"name": "accounts"}}])
        );
        assert_eq!(
            written["footprints"][0]["statementType"],
            json!("rename_table")
        );
        let read = reconstruct_folder(dir.path(), plan.snapshot.id()).unwrap();
        assert_eq!(
            keyed(&kit_rows(&read).unwrap()).unwrap(),
            keyed(&kit_rows(&renamed).unwrap()).unwrap()
        );
    }
}
