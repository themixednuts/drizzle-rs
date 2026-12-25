//! Parses drizzle Rust schema source without compiling it.
//!
//! Uses [`syn`] to turn schema source into structured data for validation,
//! analysis, and snapshot generation. Entities are recognized by
//! the *last segment* of their attribute / derive paths, so both
//! `#[SQLiteTable]` and `#[drizzle::SQLiteTable]` forms work. Supports
//! `SQLite`, `PostgreSQL`, and `MySQL` schema code.
//!
//! Attributes are read by [`crate::attributes`], as the macros read them.
//!
//! # Failure model
//!
//! `SchemaParser::parse` never panics and never silently drops items:
//!
//! * Source that fails to parse as Rust records an entry in
//!   [`ParseResult::errors`] (and produces no entities).
//! * Attributes the macros would reject at compile time also record
//!   [`ParseResult::errors`]; entities are still emitted best-effort.
//! * Constructs the parser understands but cannot fully represent (opaque
//!   view definitions, `cfg`-divergent duplicates, trait-deferred column
//!   types) record [`ParseResult::warnings`].
//!
//! # Examples
//!
//! ```rust
//! use drizzle_migrations::parser::SchemaParser;
//! use drizzle_types::Dialect;
//!
//! let code = r#"
//! #[SQLiteTable]
//! struct Users {
//!     #[column(primary, autoincrement)]
//!     id: i64,
//!     name: String,
//! }
//! "#;
//!
//! let result = SchemaParser::parse(code);
//! let users = result.table("Users", Dialect::SQLite).unwrap();
//! assert!(users.field("id").unwrap().is_primary_key());
//! ```

mod attrs;
mod cfg;
mod names;
mod types;

pub use types::*;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::attributes::{
    ViewAttributes, ViewSelect, default_name, mysql, postgres, sqlite, variant_label,
};
use crate::snapshot_builder::Duplicate;
use attrs::{Diags, is_cfg_gated, source_text};
use cfg::{CfgContext, gated_metas};
use drizzle_types::Dialect;
use drizzle_types::mysql::ddl::{InlineEnum, InlineType};
pub(crate) use names::split;
use names::{Imports, Named, ident_text, join, path_text};

// =============================================================================
// Schema Parser
// =============================================================================

/// Entry point for parsing drizzle schema source; see [`SchemaParser::parse`].
pub struct SchemaParser;

impl SchemaParser {
    /// Parses Rust schema source into a [`ParseResult`].
    ///
    /// SQLite, PostgreSQL, and MySQL entities are detected from their
    /// attributes. Never panics; problems are reported in
    /// [`ParseResult::errors`] and [`ParseResult::warnings`].
    ///
    #[must_use]
    pub fn parse(code: &str) -> ParseResult {
        Self::parse_files([("", code)])
    }

    /// Parses the files of one schema, each with its path.
    ///
    /// The path says which module a file is: `src/schema/auth.rs` is
    /// `schema::auth`. So several files can have a `Users` struct, and a path
    /// such as `auth::Users::id` finds the right one.
    #[must_use]
    pub fn parse_files<P: AsRef<Path>, C: AsRef<str>>(
        files: impl IntoIterator<Item = (P, C)>,
    ) -> ParseResult {
        let mut result = ParseResult::default();
        let mut diags = Diags::default();
        let mut parsed = Vec::new();
        for (path, source) in files {
            let path = path.as_ref();
            let file = match syn::parse_file(source.as_ref()) {
                Ok(file) => file,
                Err(error) => {
                    let start = error.span().start();
                    let file = match path.display().to_string() {
                        path if path.is_empty() => "schema source".to_owned(),
                        path => format!("`{path}`"),
                    };
                    diags.errors.push(format!(
                        "failed to parse {file} as Rust (line {}, column {}): {error}",
                        start.line,
                        start.column + 1
                    ));
                    continue;
                }
            };
            parsed.push((normalized(path), source, file));
        }

        let files = parsed.iter().map(|(path, _, file)| (path.as_path(), file));
        let modules = Modules::new(files);
        let mut imports = Imports::default();
        let mut next_order = 0;
        for (path, source, file) in parsed {
            let (module, gate) = modules.of_file(&path);
            if gate == Gate::Closed {
                continue;
            }
            let source = source.as_ref();
            let mut walker = Walker {
                source: source.strip_prefix('\u{feff}').unwrap_or(source),
                result: &mut result,
                diags: &mut diags,
                imports: &mut imports,
                next_order: &mut next_order,
                module,
                is_gated: gate == Gate::Unknown,
            };
            walker.walk_items(&file.items);
        }

        resolve_paths(&mut result, &imports, &mut diags);
        let replaced = drop_gated_duplicates(&mut result, &mut diags);
        resolve_column_types(&mut result, &imports, &replaced, &mut diags);
        result.warnings.extend(diags.warnings);
        result.errors.extend(diags.errors);
        validate_mysql_database_scope(&mut result);
        if result.errors.is_empty() {
            result.errors = crate::snapshot_builder::conflicts(&result);
        }
        result
    }
}

/// Whether the compiler sees the code under some attributes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Gate {
    Open,
    /// It is behind a `#[cfg(...)]` that the parser cannot decide.
    Unknown,
    Closed,
}

impl Gate {
    fn of(attrs: &[syn::Attribute]) -> Self {
        if !CfgContext::default().is_active(attrs) {
            Self::Closed
        } else if is_cfg_gated(attrs) {
            Self::Unknown
        } else {
            Self::Open
        }
    }
}

/// The modules that the parsed files declare. A file is known by its path, as
/// the files can be of several crates, which have modules of the same names.
#[derive(Default)]
struct Modules {
    /// The gate that `#![cfg(...)]` puts each parsed file behind.
    files: HashMap<PathBuf, Gate>,
    /// Where each file is declared, also those that are not parsed.
    declared: HashMap<PathBuf, Vec<Declaration>>,
}

/// `mod name;` somewhere in a file.
struct Declaration {
    file: PathBuf,
    /// The name, after those of the inline modules around it.
    module: String,
    gate: Gate,
    /// Whether `#[path = "..."]` names the file.
    has_path: bool,
}

impl Modules {
    fn new<'a>(files: impl Iterator<Item = (&'a Path, &'a syn::File)>) -> Self {
        let files: Vec<_> = files.collect();
        let mut modules = Self {
            files: files
                .iter()
                .map(|(path, file)| ((*path).to_owned(), Gate::of(&file.attrs)))
                .collect(),
            declared: HashMap::new(),
        };
        // Where a file's modules are depends on how the file is declared, by
        // another one whose modules have to be found first.
        let mut dirs = Vec::new();
        for _ in 0..=files.len() {
            let known = files.iter().map(|(path, _)| modules.dir_of(path));
            let known: Vec<_> = known.collect();
            if known == dirs {
                break;
            }
            modules.declared.clear();
            for ((path, file), dir) in files.iter().zip(&known) {
                modules.declare(path, "", Gate::Open, dir, &file.items);
            }
            dirs = known;
        }
        modules
    }

    /// The directory of the modules that the file declares without a `#[path]`.
    fn dir_of(&self, path: &Path) -> PathBuf {
        let beside = path.parent().unwrap_or(Path::new(""));
        let declared = self.declared.get(path).into_iter().flatten();
        let by_others = declared.filter(|declaration| declaration.file != path);
        let is_beside = match by_others.map(|declaration| declaration.has_path).min() {
            _ if path.file_stem().is_some_and(|name| name == "mod") => true,
            Some(has_path) => has_path,
            None => is_module_root(path) || is_target_root(path),
        };
        if is_beside {
            beside.to_owned()
        } else {
            path.with_extension("")
        }
    }

    /// Adds the modules in `outer`, an inline module of `file` or the file
    /// itself, which has its files in `dir`.
    fn declare(
        &mut self,
        file: &Path,
        outer: &str,
        outer_gate: Gate,
        dir: &Path,
        items: &[syn::Item],
    ) {
        for item in items {
            let syn::Item::Mod(item) = item else { continue };
            let name = ident_text(&item.ident);
            let module = join(outer, &name);
            let gate = Gate::of(&item.attrs).max(outer_gate);
            let path = item.attrs.iter().find_map(|attr| match &attr.meta {
                syn::Meta::NameValue(meta) if meta.path.is_ident("path") => string(&meta.value),
                _ => None,
            });
            let has_path = path.is_some();
            let paths = match (&item.content, path) {
                (Some((_, nested)), path) => {
                    let dir = match path {
                        // Beside the file, as below.
                        Some(path) if outer.is_empty() => file.parent().unwrap_or(dir).join(path),
                        path => dir.join(path.unwrap_or_else(|| name.clone())),
                    };
                    self.declare(file, &module, gate, &dir, nested);
                    // No such file exists, but those in the directory are in
                    // the module.
                    vec![dir.with_extension("rs")]
                }
                // Beside the file, but in the directory of an inline module.
                (None, Some(path)) if outer.is_empty() => {
                    vec![file.parent().unwrap_or(dir).join(path)]
                }
                (None, Some(path)) => vec![dir.join(path)],
                (None, None) => {
                    let dir = dir.join(name);
                    vec![dir.with_extension("rs"), dir.join("mod.rs")]
                }
            };
            for path in paths {
                self.declared
                    .entry(normalized(&path))
                    .or_default()
                    .push(Declaration {
                        file: file.to_owned(),
                        module: module.clone(),
                        gate,
                        has_path,
                    });
            }
        }
    }

    /// The module that the file is, and its gate. Of several declarations, the
    /// most open one counts.
    fn of_file(&self, path: &Path) -> (String, Gate) {
        self.follow(path, &mut Vec::new())
            .unwrap_or_else(|| (file_module(path), Gate::Open))
    }

    /// [`of_file`](Self::of_file), or `None` if the file declares itself
    /// through the `inner` ones.
    fn follow(&self, path: &Path, inner: &mut Vec<PathBuf>) -> Option<(String, Gate)> {
        if inner.iter().any(|file| file == path) {
            return None;
        }
        inner.push(path.to_owned());
        let declared = self.declared.get(path).into_iter().flatten();
        let declared = declared.filter_map(|declaration| {
            let (outer, gate) = self.follow(&declaration.file, inner)?;
            let module = join(&outer, &declaration.module);
            Some((gate.max(declaration.gate), declaration.has_path, module))
        });
        let first = declared.min_by_key(|(gate, has_path, _)| (*gate, *has_path));
        let (module, gate) = match first {
            // Cargo also builds the file by itself.
            Some((gate, _, module)) if is_target_root(path) => (module, gate.min(Gate::Unknown)),
            Some((gate, _, module)) => (module, gate),
            // Nothing declares it, so its directory tells.
            None => {
                let outer = self.outer_files(path).into_iter();
                let gates = outer.filter_map(|file| Some(self.follow(&file, inner)?.1));
                (file_module(path), gates.min().unwrap_or(Gate::Open))
            }
        };
        inner.pop();
        let own = self.files.get(path).copied().unwrap_or(Gate::Open);
        Some((module, gate.max(own)))
    }

    /// The known files of the module that the file must be in, going by its
    /// directory.
    fn outer_files(&self, path: &Path) -> Vec<PathBuf> {
        let is_mod = path.file_stem().is_some_and(|name| name == "mod");
        if !is_mod && is_module_root(path) || is_target_root(path) {
            return Vec::new();
        }
        let dirs = path.ancestors().skip(if is_mod { 2 } else { 1 });
        for dir in dirs {
            let is_src = dir.ends_with("src");
            let mut files: Vec<_> = ["mod.rs", "lib.rs", "main.rs"]
                .map(|name| dir.join(name))
                .into();
            if !is_src {
                files.push(dir.with_extension("rs"));
            }
            files.retain(|file| self.files.contains_key(file) || self.declared.contains_key(file));
            if is_src || !files.is_empty() {
                return files;
            }
        }
        Vec::new()
    }
}

fn string(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(text),
            ..
        }) => Some(text.value()),
        _ => None,
    }
}

/// The path without `.` and `..`, as far as it says what they mean.
fn normalized(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if normal.file_name().is_some() => {
                normal.pop();
            }
            part => normal.push(part),
        }
    }
    normal
}

/// Whether the modules in the file have their files beside it.
fn is_module_root(path: &Path) -> bool {
    let name = path.file_stem().and_then(|name| name.to_str());
    matches!(name, Some("mod" | "lib" | "main"))
}

/// Whether the file is the root of a test, an example, a benchmark or one of
/// several programs of a package, whose modules have their files beside it.
fn is_target_root(path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let is_in_src = || dir.components().any(|part| part.as_os_str() == "src");
    dir.ends_with("src/bin")
        || ["tests", "examples", "benches"]
            .iter()
            .any(|name| dir.ends_with(name))
            && !is_in_src()
}

/// The path of the module that a file is.
fn file_module(path: &Path) -> String {
    let is_root = is_module_root(path);
    let path = path.with_extension("");
    let mut modules: Vec<_> = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().replace('-', "_")),
            _ => None,
        })
        .collect();
    if let Some(src) = modules.iter().rposition(|part| part == "src") {
        modules.drain(..=src);
    }
    if is_root {
        modules.pop();
    }
    modules.join("::")
}

/// The items of `dialect`, in the order of the source.
fn items_of<T: Item>(result: &mut ParseResult, dialect: Dialect) -> Vec<&mut T> {
    let items = T::all(result).values_mut();
    let mut items: Vec<_> = items.filter(|item| item.dialect() == dialect).collect();
    items.sort_by_key(|item| item.order());
    items
}

fn paths_of<T: Item>(result: &mut ParseResult, dialect: Dialect) -> Vec<String> {
    let items = items_of::<T>(result, dialect).into_iter();
    items.map(|item| item.path().to_owned()).collect()
}

/// Which of `items` the code in `module` means by `path`; it is an error if
/// that is unclear.
fn find_item<'a>(
    imports: &Imports,
    dialect: Dialect,
    items: &'a [String],
    module: &str,
    path: &str,
    desc: &str,
    diags: &mut Diags,
) -> Option<&'a str> {
    match imports.resolve(items, module, path) {
        Named::Item(item) => Some(item),
        Named::Unknown => None,
        Named::Several(items) => {
            // Of items behind mutually exclusive predicates, a build has one.
            let mut certain = items.iter().filter(|item| !diags.is_gated(dialect, item));
            match (certain.next(), certain.next()) {
                (Some(item), None) => return Some(item),
                (None, _) => return items.first().copied(),
                _ => {}
            }
            diags.errors.push(format!(
                "{desc}: `{path}` could be `{}`; write or import the path of the one you mean",
                items.join("` or `")
            ));
            None
        }
    }
}

/// Puts the path of the item in place of each path that names one, once every
/// item is known.
fn resolve_paths(result: &mut ParseResult, imports: &Imports, diags: &mut Diags) {
    for dialect in [Dialect::SQLite, Dialect::PostgreSQL, Dialect::MySQL] {
        let tables = paths_of::<ParsedTable>(result, dialect);
        let fields: HashMap<String, Vec<String>> = items_of::<ParsedTable>(result, dialect)
            .into_iter()
            .map(|table| {
                let fields = table.fields.iter().map(|field| field.name.clone());
                (table.path.clone(), fields.collect())
            })
            .collect();
        // The table's path, or its name if it is in no parsed file.
        let resolve = |path: &mut String,
                       columns: &mut dyn Iterator<Item = &String>,
                       module: &str,
                       desc: &str,
                       diags: &mut Diags| {
            let Some(table) = find_item(imports, dialect, &tables, module, path, desc, diags)
            else {
                *path = split(path).1.to_owned();
                return false;
            };
            for column in columns.filter(|column| !fields[table].contains(column)) {
                diags
                    .errors
                    .push(format!("{desc}: `{path}` has no field `{column}`"));
            }
            table.clone_into(path);
            true
        };

        for table in items_of::<ParsedTable>(result, dialect) {
            let desc = format!("table `{}`", table.name);
            let module = split(&table.path).0;
            let on_fields = table.fields.iter_mut().filter_map(|field| {
                let desc = format!("{desc}.{}", field.name);
                Some((desc, field.spec.references.as_mut()?))
            });
            let on_table = table.spec.foreign_keys.iter_mut();
            let on_table = on_table.map(|key| (desc.clone(), key));
            for (desc, key) in on_fields.chain(on_table) {
                let columns = &mut key.target_columns.iter();
                if key.target == "Self" {
                    key.target.clone_from(&table.name);
                }
                resolve(&mut key.target, columns, module, &desc, diags);
            }
        }
        for index in items_of::<ParsedIndex>(result, dialect) {
            let desc = format!("index `{}`", index.name);
            let columns = &mut index.spec.columns.iter().map(|column| &column.column);
            let table = &mut index.spec.table;
            let is_known = resolve(table, columns, split(&index.path).0, &desc, diags);
            if !is_known && !table.is_empty() {
                diags.warnings.push(format!(
                    "{desc}: no table `{table}` in the parsed schema files, so migrations leave \
                     the index out"
                ));
            }
        }
        for policy in items_of::<ParsedPolicy>(result, dialect) {
            let desc = format!("policy `{}`", policy.name);
            let module = split(&policy.path).0;
            resolve(&mut policy.table, &mut [].iter(), module, &desc, diags);
        }

        let mut items = tables;
        items.extend(paths_of::<ParsedView>(result, dialect));
        items.extend(paths_of::<ParsedIndex>(result, dialect));
        items.extend(paths_of::<ParsedPolicy>(result, dialect));
        items.extend(paths_of::<ParsedEnum>(result, dialect));
        let Some(schema) = result.schemas.get_mut(&dialect) else {
            continue;
        };
        let desc = format!("schema `{}`", schema.name);
        let module = split(&schema.path).0;
        for member in &mut schema.member_types {
            *member = find_item(imports, dialect, &items, module, member, &desc, diags)
                .unwrap_or_else(|| split(member).1)
                .to_owned();
        }
        if let Some(first) = &mut result.schema
            && first.dialect == dialect
        {
            first.clone_from(schema);
        }
    }
}

/// The items that are left out for another of their name in the database: the
/// [key](entity_key) of each, and the path of the one that stands for it.
type Replaced = HashMap<String, String>;

/// Drops the items behind a `#[cfg(...)]` whose name in the database another
/// item has, and lets that one stand for them: a build has one of the two. The
/// first is kept, unless only the other is in every build.
fn drop_gated_duplicates(result: &mut ParseResult, diags: &mut Diags) -> Replaced {
    let mut replaced = Replaced::new();
    for dialect in [Dialect::SQLite, Dialect::PostgreSQL, Dialect::MySQL] {
        let mut dropped_tables = Vec::new();
        for Duplicate { kept, dropped } in gated_duplicates(result, dialect, diags) {
            let key = entity_key(dialect, &dropped);
            result.views.remove(&key);
            result.enums.remove(&key);
            if result.tables.remove(&key).is_some() {
                dropped_tables.push(dropped.clone());
            } else if result.indexes.contains_key(&key) || result.policies.contains_key(&key) {
                // Which one is kept depends on the tables.
                continue;
            }
            diags.warnings.push(duplicate_warning(&kept, &dropped));
            // The one that was kept so far can be dropped as well.
            for by in replaced.values_mut().filter(|by| **by == dropped) {
                by.clone_from(&kept);
            }
            replaced.insert(key, kept);
        }
        for table in dropped_tables {
            let kept = &replaced[&entity_key(dialect, &table)];
            replace_table(result, dialect, kept, &table, diags);
        }
        for Duplicate { kept, dropped } in gated_duplicates(result, dialect, diags) {
            let key = entity_key(dialect, &dropped);
            result.indexes.remove(&key);
            result.policies.remove(&key);
            diags.warnings.push(duplicate_warning(&kept, &dropped));
        }
    }
    replaced
}

fn gated_duplicates(result: &ParseResult, dialect: Dialect, diags: &Diags) -> Vec<Duplicate> {
    let is_gated = |path: &str| diags.is_gated(dialect, path);
    crate::snapshot_builder::gated_duplicates(result, dialect, is_gated)
}

fn duplicate_warning(kept: &str, dropped: &str) -> String {
    format!(
        "`{kept}` and `{dropped}` have the same name in the database; keeping `{kept}` (the \
         parser cannot evaluate the #[cfg] predicates they are behind)"
    )
}

/// Lets the table `kept` stand for `dropped`, which is gone, in what refers to
/// it. An index or a policy behind a `#[cfg(...)]` goes too when `kept` has its
/// own of that name.
fn replace_table(
    result: &mut ParseResult,
    dialect: Dialect,
    kept: &str,
    dropped: &str,
    diags: &mut Diags,
) {
    let table = result.tables.get(&entity_key(dialect, kept));
    let fields: HashSet<String> = table
        .into_iter()
        .flat_map(|table| table.fields.iter().map(|field| field.name.clone()))
        .collect();
    let missing = |columns: Vec<&String>| {
        let mut columns = columns.into_iter();
        columns.find(|column| !fields.contains(*column)).cloned()
    };
    let no_field = |column: &str| {
        format!(
            "`{dropped}::{column}`, but migrations have `{kept}` in place of that table, which \
             has no such field"
        )
    };

    for table in items_of::<ParsedTable>(result, dialect) {
        let desc = format!("table `{}`", table.path);
        for key in table.foreign_keys_mut() {
            if key.target != dropped {
                continue;
            }
            kept.clone_into(&mut key.target);
            if let Some(column) = missing(key.target_columns.iter().collect()) {
                let uses = no_field(&column);
                diags.errors.push(format!("{desc} uses {uses}"));
            }
        }
    }

    let mut gone = Vec::new();
    // Only PostgreSQL tells `ix` from `IX`.
    let index_key = |name: &str| match dialect {
        Dialect::PostgreSQL => name.to_owned(),
        Dialect::SQLite | Dialect::MySQL => name.to_lowercase(),
    };
    let indexes = items_of::<ParsedIndex>(result, dialect);
    let own: HashMap<String, String> = indexes
        .iter()
        .filter(|index| index.spec.table == kept)
        .map(|index| (index_key(&index.spec.name), index.path.clone()))
        .collect();
    for index in indexes {
        if index.spec.table != dropped {
            continue;
        }
        let is_gated = diags.is_gated(dialect, &index.path);
        if let Some(own) = own.get(&index_key(&index.spec.name)).filter(|_| is_gated) {
            diags.warnings.push(duplicate_warning(own, &index.path));
            gone.push(entity_key(dialect, &index.path));
            continue;
        }
        kept.clone_into(&mut index.spec.table);
        let columns = index.spec.columns.iter().map(|column| &column.column);
        if let Some(column) = missing(columns.collect()) {
            let uses = no_field(&column);
            if is_gated {
                diags.warnings.push(format!(
                    "migrations leave out index `{}`: it uses {uses}",
                    index.path
                ));
                gone.push(entity_key(dialect, &index.path));
            } else {
                diags
                    .errors
                    .push(format!("index `{}` uses {uses}", index.path));
            }
        }
    }
    let policies = items_of::<ParsedPolicy>(result, dialect);
    let own: HashMap<String, String> = policies
        .iter()
        .filter(|policy| policy.table == kept)
        .map(|policy| (policy.sql_name.clone(), policy.path.clone()))
        .collect();
    for policy in policies {
        if policy.table != dropped {
            continue;
        }
        let own = own.get(&policy.sql_name);
        if let Some(own) = own.filter(|_| diags.is_gated(dialect, &policy.path)) {
            diags.warnings.push(duplicate_warning(own, &policy.path));
            gone.push(entity_key(dialect, &policy.path));
        } else {
            kept.clone_into(&mut policy.table);
        }
    }
    for key in gone {
        result.indexes.remove(&key);
        result.policies.remove(&key);
    }
}

/// Gives each column that stores an enum the type and the default that follow
/// from the enum, once every enum is known: an enum may be declared after the
/// table that uses it. A type that is no enum has an impl the parser cannot
/// run, so its column gets a type that takes any value.
///
/// A column can name an enum that is `replaced`.
fn resolve_column_types(
    result: &mut ParseResult,
    imports: &Imports,
    replaced: &Replaced,
    diags: &mut Diags,
) {
    for dialect in [Dialect::SQLite, Dialect::PostgreSQL, Dialect::MySQL] {
        let mut enums = paths_of::<ParsedEnum>(result, dialect);
        let of_dialect = entity_key(dialect, "");
        enums.extend(
            replaced
                .iter()
                .filter(|(_, by)| result.enums.contains_key(&entity_key(dialect, by)))
                .filter_map(|(key, _)| key.strip_prefix(&of_dialect).map(str::to_owned)),
        );
        let parsed_enums = std::mem::take(&mut result.enums);
        for table in items_of::<ParsedTable>(result, dialect) {
            let module = split(&table.path).0.to_owned();
            for field in &mut table.fields {
                let desc = format!("table `{}`.{}", table.name, field.name);
                let path = field.type_path().unwrap_or_else(|| field.ty.clone());
                let spec = &mut field.spec;
                if spec.sql_type.is_none() || spec.is_enum {
                    let item = find_item(imports, dialect, &enums, &module, &path, &desc, diags);
                    let item = item.map(|item| {
                        let key = entity_key(dialect, item);
                        let by = replaced.get(&key).map(|by| entity_key(dialect, by));
                        &parsed_enums[&by.unwrap_or(key)]
                    });
                    if item.is_none() {
                        diags
                            .warnings
                            .push(unknown_type(&desc, &path, spec, dialect));
                    }
                    if let (Some(parsed), Some(variant)) = (item, &spec.default_variant)
                        && parsed.index_of(variant).is_none()
                    {
                        diags.errors.push(format!(
                            "{desc}: the default `{variant}` is not a variant of `{}`",
                            parsed.path
                        ));
                    }
                    store_type(spec, split(&path).1, item, dialect);
                }
                spec.default_variant = None;
            }
        }
        result.enums = parsed_enums;
    }
}

/// Warns that no parsed enum has the type `path` of a column.
fn unknown_type(desc: &str, path: &str, spec: &ColumnSpec, dialect: Dialect) -> String {
    if spec.is_enum {
        format!(
            "{desc}: no enum `{path}` in the parsed schema files, so its values and storage are \
             unknown; add the file that declares it to the schema paths"
        )
    } else {
        format!(
            "{desc}: unknown Rust type `{path}`; only its column trait knows how it is stored, so \
             the column is recorded as {}",
            any_type(dialect)
        )
    }
}

/// Completes the column of a field whose type is the enum `parsed`, or a type
/// that only has the `name`.
fn store_type(spec: &mut ColumnSpec, name: &str, parsed: Option<&ParsedEnum>, dialect: Dialect) {
    let Some(parsed) = parsed else {
        let is_enum = spec.is_enum;
        spec.sql_type
            .get_or_insert_with(|| match (dialect, is_enum) {
                // The enum has a type of its name unless it is stored as text or
                // a number.
                (Dialect::PostgreSQL, true) => name.to_owned(),
                (Dialect::SQLite, true) => "TEXT".to_owned(),
                _ => any_type(dialect).to_owned(),
            });
        if dialect == Dialect::PostgreSQL && is_enum {
            spec.type_schema = Some("public".to_owned());
        }
        return;
    };

    let is_integer = matches!(parsed.storage, PgEnumStorage::Integer(_));
    match dialect {
        Dialect::SQLite => {
            let stored = if is_integer { "INTEGER" } else { "TEXT" };
            spec.sql_type.get_or_insert_with(|| stored.to_owned());
        }
        Dialect::PostgreSQL => {
            let stored = parsed.storage.column_type().unwrap_or(&parsed.name);
            spec.sql_type = Some(stored.to_owned());
            if parsed.storage == PgEnumStorage::Native {
                let schema = parsed.schema.clone();
                spec.type_schema = Some(schema.unwrap_or_else(|| "public".to_owned()));
            }
        }
        Dialect::MySQL => {
            let values: Vec<_> = parsed.variants.iter().map(|v| format!("'{v}'")).collect();
            spec.sql_type = Some(format!("ENUM({})", values.join(", ")));
            let values = InlineEnum::new(parsed.variants.iter().cloned());
            spec.mysql_values = Some(InlineType::Enum(values));
        }
    }
    let Some(variant) = spec.default_variant.take() else {
        return;
    };
    if !is_integer {
        spec.default = Some(format!("'{variant}'"));
    } else if let Some(index) = parsed.index_of(&variant) {
        spec.default = Some(parsed.discriminants[index].to_string());
    }
}

/// The type of a column that may hold any value.
const fn any_type(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::SQLite => "ANY",
        Dialect::PostgreSQL | Dialect::MySQL => "TEXT",
    }
}

/// MySQL migration snapshots represent one selected database at a time. The
/// table macro permits a `DATABASE` qualifier because it is needed for normal
/// query DDL, but a migration diff cannot safely turn that into an implicit
/// cross-database move. Restrict the parsed *schema selection* to one explicit
/// database; unqualified tables share the configured/default scope and are
/// therefore allowed alongside that one name.
fn validate_mysql_database_scope(result: &mut ParseResult) {
    let selected = result.schemas.get(&Dialect::MySQL).map(|schema| {
        schema
            .member_types
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
    });
    let mut databases: Vec<&str> = result
        .tables
        .values()
        .filter(|table| table.dialect == Dialect::MySQL)
        .filter(|table| {
            selected
                .as_ref()
                .is_none_or(|members| members.contains(table.path.as_str()))
        })
        .filter_map(|table| table.spec.database.as_deref())
        .collect();
    databases.extend(
        result
            .views
            .values()
            .filter(|view| view.dialect == Dialect::MySQL)
            .filter(|view| {
                selected
                    .as_ref()
                    .is_none_or(|members| members.contains(view.path.as_str()))
            })
            .filter_map(|view| view.database.as_deref()),
    );
    databases.sort_unstable();
    databases.dedup();
    if databases.len() > 1 {
        result.errors.push(format!(
            "MySQL migration schema selects multiple databases ({}) — migrations operate on one database scope and do not support cross-database moves",
            databases.join(", ")
        ));
    }
}

/// Collects the items of one file.
struct Walker<'a> {
    source: &'a str,
    result: &'a mut ParseResult,
    diags: &'a mut Diags,
    imports: &'a mut Imports,
    next_order: &'a mut usize,
    /// The path of the module around the current item.
    module: String,
    /// Whether that module is behind such a `#[cfg(...)]`.
    is_gated: bool,
}

impl Walker<'_> {
    fn next_order(&mut self) -> usize {
        let order = *self.next_order;
        *self.next_order += 1;
        order
    }

    fn walk_items(&mut self, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Struct(item_struct) => self.visit_struct(item_struct),
                syn::Item::Enum(item_enum) => self.visit_enum(item_enum),
                syn::Item::Use(item_use) => self.imports.add(&self.module, &item_use.tree),
                syn::Item::Mod(item_mod) => {
                    let gate = Gate::of(&item_mod.attrs);
                    if let Some((_, nested)) = &item_mod.content
                        && gate != Gate::Closed
                    {
                        let inner = join(&self.module, &ident_text(&item_mod.ident));
                        let is_gated = self.is_gated || gate == Gate::Unknown;
                        let outer = std::mem::replace(&mut self.module, inner);
                        let was_gated = std::mem::replace(&mut self.is_gated, is_gated);
                        self.walk_items(nested);
                        self.module = outer;
                        self.is_gated = was_gated;
                    }
                }
                _ => {}
            }
        }
    }

    /// Adds an item. Of several definitions with one path, the first is kept.
    ///
    /// That is how items behind mutually exclusive `#[cfg(...)]` predicates
    /// look here, since the parser reads the source before the compiler drops
    /// some. If they differ, a warning says which one the snapshot has.
    /// Without a `#[cfg(...)]`, two files declare the item.
    fn add<T: Item>(&mut self, desc: &str, attrs: &[syn::Attribute], item: T) {
        let key = entity_key(item.dialect(), item.path());
        let is_gated = self.is_gated || is_cfg_gated(attrs);
        let Some(existing) = T::all(self.result).get(&key) else {
            if is_gated {
                self.diags.gated.insert(key.clone());
            }
            T::all(self.result).insert(key, item);
            return;
        };
        let item = item.with_order(existing.order());
        if format!("{existing:?}") == format!("{item:?}") {
            return;
        }
        if is_gated || self.diags.gated.contains(&key) {
            self.diags.warnings.push(format!(
                "{desc}: duplicate definition differs from the first one; keeping the first (the \
                 parser cannot evaluate the #[cfg] predicates they are behind)"
            ));
        } else {
            self.diags.errors.push(format!(
                "{desc}: another item has the path `{}`; rename one, or parse the files under \
                 different paths",
                item.path()
            ));
        }
    }

    fn visit_struct(&mut self, item: &syn::ItemStruct) {
        // Dialect-marker attributes are matched by *last* path segment so
        // path-form attributes (`#[drizzle::SQLiteTable]`) are recognized. A
        // struct may carry one per dialect, each behind `cfg_attr`; each is
        // read through its own dialect's view of the struct.
        let markers = item_markers(&item.attrs, &STRUCT_MARKERS, false);
        if !markers.is_empty() {
            for (name, dialect, cx) in dialect_views(&markers) {
                if !cx.is_active(&item.attrs) {
                    continue;
                }
                let view = struct_view(item, &cx);
                let Some(attr) = view
                    .attrs
                    .iter()
                    .find(|attr| last_segment(attr.path()).is_some_and(|last| last == name))
                    .cloned()
                else {
                    continue;
                };
                match name {
                    "SQLiteTable" | "PostgresTable" | "MySQLTable" => {
                        self.visit_table(&view, &attr, dialect);
                    }
                    "SQLiteIndex" | "PostgresIndex" | "MySQLIndex" => {
                        self.visit_index(&view, &attr, dialect);
                    }
                    "SQLiteView" | "PostgresView" | "MySQLView" => {
                        self.visit_view(&view, &attr, dialect);
                    }
                    _ => self.visit_policy(&view, &attr),
                }
            }
            return;
        }

        // Schema structs are recognized through their derive list.
        let markers = item_markers(&item.attrs, &SCHEMA_DERIVES, true);
        for (_, dialect, cx) in dialect_views(&markers) {
            if cx.is_active(&item.attrs) {
                self.visit_schema(&struct_view(item, &cx), dialect);
            }
        }
    }

    fn visit_table(&mut self, item: &syn::ItemStruct, attr: &syn::Attribute, dialect: Dialect) {
        let name = ident_text(&item.ident);
        let desc = format!("table `{name}`");
        let (source, diags) = (self.source, &mut *self.diags);
        let table = match dialect {
            Dialect::SQLite => attrs::table::<sqlite::Column>(attr, item, source, &desc, diags),
            Dialect::PostgreSQL => {
                attrs::table::<postgres::Column>(attr, item, source, &desc, diags)
            }
            Dialect::MySQL => attrs::table::<mysql::Column>(attr, item, source, &desc, diags),
        };
        let Some((spec, fields)) = table else { return };
        let table = ParsedTable {
            path: join(&self.module, &name),
            name,
            attr: source_text(source, attr),
            fields,
            dialect,
            spec,
            order: self.next_order(),
        };
        if self.result.dialect == Dialect::default() {
            self.result.dialect = dialect;
        }
        self.add(&desc, &item.attrs, table);
    }

    fn visit_index(&mut self, item: &syn::ItemStruct, attr: &syn::Attribute, dialect: Dialect) {
        let name = ident_text(&item.ident);
        let desc = format!("index `{name}`");
        let spec = attrs::index_spec(attr, item, dialect, &desc, self.diags);
        let index = ParsedIndex {
            path: join(&self.module, &name),
            name,
            attr: source_text(self.source, attr),
            columns: spec
                .columns
                .iter()
                .map(|column| format!("{}::{}", spec.table, column.column))
                .collect(),
            dialect,
            spec,
            order: self.next_order(),
        };
        self.add(&desc, &item.attrs, index);
    }

    fn visit_view(&mut self, item: &syn::ItemStruct, attr: &syn::Attribute, dialect: Dialect) {
        let name = ident_text(&item.ident);
        let desc = format!("view `{name}`");
        let view = match dialect {
            Dialect::SQLite => {
                let attrs = attrs::view_attributes(attr, &desc, self.diags);
                self.view::<sqlite::View>(item, attr, dialect, attrs).0
            }
            Dialect::PostgreSQL => {
                let attrs = attrs::view_attributes(attr, &desc, self.diags);
                let (view, keys) = self.view::<postgres::View>(item, attr, dialect, attrs);
                if keys.with_options.is_some() {
                    self.diags.warnings.push(format!(
                        "{desc}: its `with` options are an expression, which only runs in the \
                         program; migrations leave them out"
                    ));
                }
                ParsedView {
                    schema: keys.schema,
                    materialized: keys.materialized,
                    with_no_data: keys.with_no_data,
                    using: keys.using,
                    tablespace: keys.tablespace,
                    ..view
                }
            }
            Dialect::MySQL => {
                let attrs = attrs::view_attributes(attr, &desc, self.diags);
                let (view, keys) = self.view::<mysql::View>(item, attr, dialect, attrs);
                ParsedView {
                    database: keys.database,
                    mysql_algorithm: keys.algorithm,
                    mysql_sql_security: keys.sql_security,
                    mysql_check_option: keys.check_option,
                    ..view
                }
            }
        };

        self.add(&desc, &item.attrs, view);
    }

    /// The view without the keys only its dialect has, which come with it.
    fn view<D>(
        &mut self,
        item: &syn::ItemStruct,
        attr: &syn::Attribute,
        dialect: Dialect,
        attrs: ViewAttributes<D>,
    ) -> (ParsedView, D) {
        let (definition, has_opaque_definition) = match attrs.select {
            Some(ViewSelect::SQL(sql)) => (Some(sql), false),
            Some(ViewSelect::Expr(_) | ViewSelect::Query(_)) => (None, true),
            None => (None, false),
        };
        let view = ParsedView {
            path: join(&self.module, &ident_text(&item.ident)),
            name: ident_text(&item.ident),
            attr: source_text(self.source, attr),
            dialect,
            sql_name: attrs.name.unwrap_or_else(|| default_name(&item.ident)),
            definition,
            has_opaque_definition,
            existing: attrs.existing,
            order: self.next_order(),
            ..ParsedView::default()
        };
        (view, attrs.dialect)
    }

    fn visit_policy(&mut self, item: &syn::ItemStruct, attr: &syn::Attribute) {
        let name = ident_text(&item.ident);
        let desc = format!("policy `{name}`");
        let data = attrs::policy_attributes(attr, &desc, self.diags);

        // The policy macro requires a tuple struct with exactly one table
        // reference.
        let table = match &item.fields {
            syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                let field = fields.unnamed.first().expect("one field");
                if let syn::Type::Path(path) = &field.ty {
                    path_text(&path.path)
                } else {
                    self.diags.errors.push(format!(
                        "{desc}: PostgresPolicy must reference a table type, e.g. \
                         struct UsersPolicy(Users);"
                    ));
                    return;
                }
            }
            _ => {
                self.diags.errors.push(format!(
                    "{desc}: PostgresPolicy must be a tuple struct with one table reference"
                ));
                return;
            }
        };

        let policy = ParsedPolicy {
            path: join(&self.module, &name),
            name,
            attr: source_text(self.source, attr),
            dialect: Dialect::PostgreSQL,
            table,
            sql_name: data.name.unwrap_or_else(|| default_name(&item.ident)),
            as_clause: data.as_clause,
            for_clause: data.for_clause,
            to: data.to,
            using: data.using,
            with_check: data.with_check,
            order: self.next_order(),
        };

        self.add(&desc, &item.attrs, policy);
    }

    fn visit_schema(&mut self, item: &syn::ItemStruct, dialect: Dialect) {
        let name = ident_text(&item.ident);
        let syn::Fields::Named(named) = &item.fields else {
            self.diags.errors.push(format!(
                "schema `{name}`: schema structs must have named fields"
            ));
            return;
        };

        let mut members = std::collections::HashMap::new();
        let mut member_types = Vec::new();
        for field in &named.named {
            let Some(ident) = &field.ident else { continue };
            members.insert(ident.to_string(), source_text(self.source, &field.ty));
            if let syn::Type::Path(path) = &field.ty {
                member_types.push(path_text(&path.path));
            }
        }

        let schema = ParsedSchema {
            path: join(&self.module, &name),
            name,
            members,
            dialect,
            member_types,
        };

        // The first schema struct of each dialect selects that dialect's
        // members; the first one overall pins the result dialect.
        self.result
            .schemas
            .entry(dialect)
            .or_insert_with(|| schema.clone());
        if self.result.schema.is_none() {
            self.result.dialect = dialect;
            self.result.schema = Some(schema);
        }
    }

    fn visit_enum(&mut self, item: &syn::ItemEnum) {
        let markers = item_markers(&item.attrs, &ENUM_DERIVES, true);
        for (_, dialect, cx) in dialect_views(&markers) {
            if !cx.is_active(&item.attrs) {
                continue;
            }
            let item = &enum_view(item, &cx);
            let name = ident_text(&item.ident);
            if dialect == Dialect::MySQL {
                if item.variants.is_empty() {
                    self.diags.errors.push(format!(
                        "enum `{name}`: MySQLEnum requires at least one variant"
                    ));
                }
                if item.attrs.iter().any(|attr| attr.path().is_ident("repr")) {
                    self.diags.errors.push(format!(
                        "enum `{name}`: MySQLEnum does not support #[repr(...)]"
                    ));
                }
                for variant in &item.variants {
                    if !matches!(variant.fields, syn::Fields::Unit) {
                        self.diags.errors.push(format!(
                            "enum `{name}`: MySQLEnum only supports fieldless variants"
                        ));
                    }
                    if variant.discriminant.is_some() {
                        self.diags.errors.push(format!(
                            "enum `{name}`: MySQLEnum variants cannot have explicit discriminants"
                        ));
                    }
                    let label = variant_label(&variant.ident);
                    if label.contains(['\'', '\\']) {
                        self.diags.errors.push(format!(
                            "enum `{name}`: MySQLEnum label `{label}` contains a quote or backslash"
                        ));
                    }
                }
            }
            let (schema, storage) = if dialect == Dialect::SQLite {
                // SQLiteEnum stores an integer by the same rule, in an
                // INTEGER column whatever the repr.
                (None, postgres_enum_storage(item, true))
            } else if dialect == Dialect::PostgreSQL {
                let (schema, text) = postgres_enum_attr(&item.attrs);
                let storage = postgres_enum_storage(item, text);
                if text && storage != PgEnumStorage::Text {
                    self.diags.errors.push(format!(
                        "enum `{name}`: #[postgres_enum(text)] cannot be combined with an integer #[repr(...)] or explicit discriminants"
                    ));
                }
                if schema.is_some() && storage != PgEnumStorage::Native {
                    self.diags.errors.push(format!(
                        "enum `{name}`: #[postgres_enum(schema = \"...\")] applies only to native enums; text- and integer-stored enums create no type"
                    ));
                }
                (schema, storage)
            } else {
                (None, PgEnumStorage::Native)
            };
            let parsed = ParsedEnum {
                discriminants: enum_discriminants(item),
                path: join(&self.module, &name),
                name: name.clone(),
                variants: item
                    .variants
                    .iter()
                    .map(|variant| variant_label(&variant.ident))
                    .collect(),
                dialect,
                schema,
                storage,
                order: self.next_order(),
            };
            self.add(&format!("enum `{name}`"), &item.attrs, parsed);
        }
    }
}

fn last_segment(path: &syn::Path) -> Option<&syn::Ident> {
    path.segments.last().map(|segment| &segment.ident)
}

/// `#[postgres_enum(schema = "...", text)]` helper-attribute values on an
/// enum item, matching the derive's own parsing.
fn postgres_enum_attr(attrs: &[syn::Attribute]) -> (Option<String>, bool) {
    let mut schema = None;
    let mut text = false;
    for attr in attrs {
        if !attr.path().is_ident("postgres_enum") || matches!(attr.meta, syn::Meta::Path(_)) {
            continue;
        }
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("schema")
                && let Ok(value) = meta.value()
                && let Ok(lit) = value.parse::<syn::LitStr>()
            {
                let name = lit.value();
                if !name.is_empty() {
                    schema = Some(name);
                }
            } else if meta.path.is_ident("text") {
                text = true;
            }
            Ok(())
        });
    }
    (schema, text)
}

/// Each variant's discriminant, resolved like the derives: an explicit
/// `= N` (or `= -N`), otherwise one more than the previous variant.
fn enum_discriminants(item: &syn::ItemEnum) -> Vec<i64> {
    let mut next = 0i64;
    item.variants
        .iter()
        .map(|variant| {
            let value = variant
                .discriminant
                .as_ref()
                .and_then(|(_, expr)| discriminant_value(expr))
                .unwrap_or(next);
            next = value.wrapping_add(1);
            value
        })
        .collect()
}

fn discriminant_value(expr: &syn::Expr) -> Option<i64> {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(int),
            ..
        }) => int.base10_parse().ok(),
        syn::Expr::Unary(syn::ExprUnary {
            op: syn::UnOp::Neg(_),
            expr,
            ..
        }) => discriminant_value(expr).map(i64::wrapping_neg),
        syn::Expr::Group(group) => discriminant_value(&group.expr),
        _ => None,
    }
}

/// Storage the `PostgresEnum` derive picks: `text` when asked, an integer
/// sized by the repr for explicit discriminants or an integer `#[repr]`
/// (`i8`/`u8`/`i16` -> `smallint`, `i64`/`u32`/`u64` -> `bigint`, otherwise
/// `integer`), a native type otherwise.
fn postgres_enum_storage(item: &syn::ItemEnum, text: bool) -> PgEnumStorage {
    let repr = item.attrs.iter().find_map(|attr| {
        if !attr.path().is_ident("repr") {
            return None;
        }
        let ident = attr.parse_args::<syn::Ident>().ok()?.to_string();
        matches!(
            ident.as_str(),
            "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
        )
        .then_some(ident)
    });
    let has_discriminants = item.variants.iter().any(|v| v.discriminant.is_some());
    if repr.is_none() && !has_discriminants {
        return if text {
            PgEnumStorage::Text
        } else {
            PgEnumStorage::Native
        };
    }
    PgEnumStorage::Integer(match repr.as_deref() {
        Some("i8" | "u8" | "i16") => "smallint",
        Some("i64" | "u32" | "u64") => "bigint",
        _ => "integer",
    })
}

/// Attribute macros that make a struct a drizzle entity.
const STRUCT_MARKERS: [(&str, Dialect); 10] = [
    ("SQLiteTable", Dialect::SQLite),
    ("PostgresTable", Dialect::PostgreSQL),
    ("MySQLTable", Dialect::MySQL),
    ("SQLiteIndex", Dialect::SQLite),
    ("PostgresIndex", Dialect::PostgreSQL),
    ("MySQLIndex", Dialect::MySQL),
    ("SQLiteView", Dialect::SQLite),
    ("PostgresView", Dialect::PostgreSQL),
    ("MySQLView", Dialect::MySQL),
    ("PostgresPolicy", Dialect::PostgreSQL),
];

/// Derives that make a struct a schema.
const SCHEMA_DERIVES: [(&str, Dialect); 3] = [
    ("SQLiteSchema", Dialect::SQLite),
    ("PostgresSchema", Dialect::PostgreSQL),
    ("MySQLSchema", Dialect::MySQL),
];

/// Derives that make an enum a column type.
const ENUM_DERIVES: [(&str, Dialect); 3] = [
    ("SQLiteEnum", Dialect::SQLite),
    ("PostgresEnum", Dialect::PostgreSQL),
    ("MySQLEnum", Dialect::MySQL),
];

/// A dialect marker on an item, with the predicate key of the `cfg_attr`
/// gating it (`None` when written plainly).
type Marker = (&'static str, Dialect, Option<String>);

/// The `markers` an item carries, as attribute macros or (with `derives`)
/// inside `#[derive(...)]`, directly or behind `cfg_attr`. Matched by last
/// path segment, so `#[drizzle::SQLiteTable]` and
/// `#[derive(drizzle::postgres::PostgresEnum)]` count.
fn item_markers(
    attrs: &[syn::Attribute],
    markers: &[(&'static str, Dialect)],
    derives: bool,
) -> Vec<Marker> {
    let lookup = |path: &syn::Path| {
        let last = path.segments.last()?.ident.to_string();
        markers.iter().find(|(name, _)| *name == last).copied()
    };
    let mut found = Vec::new();
    for (meta, gate) in gated_metas(attrs) {
        if !derives {
            if let Some((name, dialect)) = lookup(meta.path()) {
                found.push((name, dialect, gate));
            }
            continue;
        }
        let syn::Meta::List(list) = &meta else {
            continue;
        };
        if !list.path.is_ident("derive") {
            continue;
        }
        let Ok(paths) = list.parse_args_with(
            syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
        ) else {
            continue;
        };
        for path in &paths {
            if let Some((name, dialect)) = lookup(path) {
                found.push((name, dialect, gate.clone()));
            }
        }
    }
    found
}

/// One view per dialect among `markers` (the first marker of each dialect):
/// its own gate on, the gates of the item's other dialects off.
fn dialect_views(markers: &[Marker]) -> Vec<(&'static str, Dialect, CfgContext)> {
    let mut views: Vec<(&'static str, Dialect, CfgContext)> = Vec::new();
    for (name, dialect, gate) in markers {
        if views.iter().any(|(_, seen, _)| seen == dialect) {
            continue;
        }
        let others = markers
            .iter()
            .filter(|(_, other, _)| other != dialect)
            .filter_map(|(_, _, gate)| gate.as_deref());
        views.push((
            name,
            *dialect,
            CfgContext::for_dialect(gate.as_deref(), others),
        ));
    }
    views
}

/// The struct as one dialect's build sees it: `cfg_attr` unrolled and
/// fields whose `#[cfg]` is false left out.
fn struct_view(item: &syn::ItemStruct, cx: &CfgContext) -> syn::ItemStruct {
    let mut view = item.clone();
    view.attrs = cx.expand(&item.attrs);
    let fields = match &mut view.fields {
        syn::Fields::Named(named) => Some(&mut named.named),
        syn::Fields::Unnamed(unnamed) => Some(&mut unnamed.unnamed),
        syn::Fields::Unit => None,
    };
    if let Some(fields) = fields {
        *fields = std::mem::take(fields)
            .into_iter()
            .filter(|field| cx.is_active(&field.attrs))
            .map(|mut field| {
                field.attrs = cx.expand(&field.attrs);
                field
            })
            .collect();
    }
    view
}

/// The enum as one dialect's build sees it: `cfg_attr` unrolled and
/// variants whose `#[cfg]` is false left out.
fn enum_view(item: &syn::ItemEnum, cx: &CfgContext) -> syn::ItemEnum {
    let mut view = item.clone();
    view.attrs = cx.expand(&item.attrs);
    view.variants = std::mem::take(&mut view.variants)
        .into_iter()
        .filter(|variant| cx.is_active(&variant.attrs))
        .map(|mut variant| {
            variant.attrs = cx.expand(&variant.attrs);
            variant
        })
        .collect();
    view
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use drizzle_types::mysql::ddl::{
        IndexAlgorithm, IndexLock, IndexMethod, ViewAlgorithm, ViewCheckOption, ViewSqlSecurity,
    };

    #[test]
    fn test_parse_simple_table() {
        let code = r#"
#[SQLiteTable]
struct Users {
    #[column(primary, autoincrement)]
    id: i64,
    name: String,
    email: Option<String>,
}
"#;
        let result = SchemaParser::parse(code);
        assert_eq!(result.dialect, Dialect::SQLite);
        assert!(result.errors.is_empty(), "{:?}", result.errors);

        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert_eq!(users.name, "Users");
        assert_eq!(users.fields.len(), 3);

        let id_field = users.field("id").unwrap();
        assert!(id_field.has_attr("primary"));
        assert!(id_field.has_attr("autoincrement"));
        assert!(id_field.is_primary_key());
        assert!(id_field.is_autoincrement());

        let email_field = users.field("email").unwrap();
        assert!(email_field.is_nullable());
    }

    #[test]
    fn test_parse_table_with_options() {
        let code = r#"
#[SQLiteTable(strict, without_rowid)]
struct Products {
    #[column(primary)]
    id: String,
    name: String,
}
"#;
        let result = SchemaParser::parse(code);
        let products = result.table("Products", Dialect::SQLite).unwrap();
        assert!(products.has_table_attr("strict"));
        assert!(products.has_table_attr("without_rowid"));
        assert!(products.is_strict());
        assert!(products.is_without_rowid());
    }

    #[test]
    fn test_uppercase_markers_are_recognized() {
        // P1: the macros match markers case-insensitively; `#[column(PRIMARY)]`
        // and friends must not be lost.
        let code = r#"
#[SQLiteTable(STRICT)]
struct Users {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i64,
    #[column(UNIQUE)]
    email: String,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert!(users.is_strict());
        assert!(users.field("id").unwrap().is_primary_key());
        assert!(users.field("id").unwrap().is_autoincrement());
        assert!(users.field("email").unwrap().is_unique());
    }

    #[test]
    fn test_no_phantom_constraints() {
        // P2: substring matches must not produce phantom constraints.
        let code = r#"
#[SQLiteTable(name = "strict_mode")]
struct Config {
    #[column(name = "primary_email")]
    email: String,
}
"#;
        let result = SchemaParser::parse(code);
        let config = result.table("Config", Dialect::SQLite).unwrap();
        assert!(!config.is_strict(), "table name must not imply STRICT");
        assert!(
            !config.field("email").unwrap().is_primary_key(),
            "column name must not imply PRIMARY KEY"
        );
    }

    #[test]
    fn test_parse_index() {
        let code = r#"
#[SQLiteIndex(unique)]
struct IdxUsersEmail(Users::email);
"#;
        let result = SchemaParser::parse(code);
        let idx = result.index("IdxUsersEmail", Dialect::SQLite).unwrap();
        assert!(idx.is_unique());
        assert_eq!(idx.columns, vec!["Users::email"]);
    }

    #[test]
    fn test_parse_mysql_index_options() {
        let code = r#"
#[MySQLIndex(unique, using = "HASH", algorithm = "INPLACE", lock = "NONE")]
struct IdxUsersEmail(Users::email);
"#;
        let result = SchemaParser::parse(code);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let idx = result.index("IdxUsersEmail", Dialect::MySQL).unwrap();
        assert!(idx.is_unique());
        assert_eq!(idx.spec.mysql_using, Some(IndexMethod::Hash));
        assert_eq!(idx.spec.mysql_algorithm, Some(IndexAlgorithm::Inplace));
        assert_eq!(idx.spec.mysql_lock, Some(IndexLock::None));
    }

    #[test]
    fn test_parse_mysql_schema_producer_metadata() {
        let code = r#"
#[derive(MySQLEnum)]
enum Status {
    Draft,
    Published,
}

#[MySQLTable(
    DATABASE = "app",
    TEMPORARY,
    ENGINE = "InnoDB",
    CHARSET = "utf8mb4",
    COLLATE = "utf8mb4_0900_ai_ci",
    COMMENT = "application users"
)]
struct Users {
    #[column(PRIMARY, AUTO_INCREMENT)]
    id: i64,
    #[column(ENUM, CHARSET = "utf8mb4", COLLATE = "utf8mb4_bin", COMMENT = "lifecycle")]
    status: Status,
    #[column(SET("admin", "editor"))]
    roles: String,
    #[column(DATETIME(6), ON_UPDATE = "CURRENT_TIMESTAMP(6)")]
    updated_at: chrono::NaiveDateTime,
    #[column(INT, generated(stored, "id + 1"))]
    derived_id: i32,
}
"#;

        let result = SchemaParser::parse(code);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let users = result.table("Users", Dialect::MySQL).unwrap();
        assert_eq!(users.spec.database.as_deref(), Some("app"));
        assert!(users.spec.temporary);
        assert_eq!(users.spec.engine.as_deref(), Some("InnoDB"));
        assert_eq!(users.spec.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(users.spec.collate.as_deref(), Some("utf8mb4_0900_ai_ci"));
        assert_eq!(users.spec.comment.as_deref(), Some("application users"));

        let id = users.field("id").unwrap();
        assert!(id.spec.primary);
        assert!(id.spec.autoincrement);
        assert_eq!(id.spec.sql_type.as_deref(), Some("BIGINT"));

        let status = users.field("status").unwrap();
        assert_eq!(
            status.spec.sql_type.as_deref(),
            Some("ENUM('Draft', 'Published')")
        );
        assert!(status.spec.is_enum);
        assert_eq!(
            status.spec.mysql_values,
            Some(InlineType::Enum(InlineEnum::new(["Draft", "Published"])))
        );
        assert_eq!(status.spec.charset.as_deref(), Some("utf8mb4"));
        assert_eq!(status.spec.collate.as_deref(), Some("utf8mb4_bin"));
        assert_eq!(status.spec.comment.as_deref(), Some("lifecycle"));

        let roles = users.field("roles").unwrap();
        assert_eq!(
            roles.spec.sql_type.as_deref(),
            Some("SET('admin', 'editor')")
        );
        assert_eq!(
            roles.spec.mysql_values,
            Some(InlineType::Set(InlineEnum::new(["admin", "editor"])))
        );

        let updated_at = users.field("updated_at").unwrap();
        assert_eq!(updated_at.spec.sql_type.as_deref(), Some("DATETIME(6)"));
        assert_eq!(
            updated_at.spec.mysql_on_update.as_deref(),
            Some("CURRENT_TIMESTAMP(6)")
        );
        assert_eq!(
            users.field("derived_id").unwrap().spec.generated,
            Some(GeneratedColumn {
                expression: "id + 1".to_string(),
                stored: true,
            })
        );

        assert_eq!(
            result
                .parsed_enum("Status", Dialect::MySQL)
                .unwrap()
                .variants,
            vec!["Draft", "Published"]
        );
    }

    #[test]
    fn test_mysql_schema_rejects_multiple_database_scopes() {
        let code = r#"
#[MySQLTable(DATABASE = "catalog")]
struct Products { id: i64 }

#[MySQLTable(DATABASE = "identity")]
struct Users { id: i64 }

#[derive(MySQLSchema)]
struct AppSchema {
    products: Products,
    users: Users,
}
"#;

        let result = SchemaParser::parse(code);
        assert!(result.errors.iter().any(|error| {
            error.contains("multiple databases") && error.contains("cross-database moves")
        }));
    }

    #[test]
    fn test_parse_schema() {
        let code = r#"
#[SQLiteTable]
struct Users {
    id: i64,
}

#[derive(SQLiteSchema)]
struct AppSchema {
    users: Users,
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.schema.is_some());
        let schema = result.schema.unwrap();
        assert_eq!(schema.name, "AppSchema");
        assert!(schema.members.contains_key("users"));
    }

    #[test]
    fn test_parse_postgres_table() {
        let code = r#"
#[PostgresTable(schema = "auth")]
struct Users {
    #[column(primary, identity)]
    id: i32,
    name: String,
}
"#;
        let result = SchemaParser::parse(code);
        assert_eq!(result.dialect, Dialect::PostgreSQL);

        let users = result.table("Users", Dialect::PostgreSQL).unwrap();
        assert_eq!(users.dialect, Dialect::PostgreSQL);
        assert_eq!(users.schema_name().as_deref(), Some("auth"));
        assert!(users.field("id").unwrap().spec.identity.is_some());
    }

    #[test]
    fn test_parse_field_with_references() {
        let code = r#"
#[SQLiteTable]
struct Posts {
    #[column(primary)]
    id: i64,
    #[column(references = Users::id, on_delete = Cascade)]
    user_id: i64,
}
"#;
        let result = SchemaParser::parse(code);
        let posts = result.table("Posts", Dialect::SQLite).unwrap();
        let user_id = posts.field("user_id").unwrap();

        assert_eq!(user_id.references(), Some("Users::id".to_string()));
        assert_eq!(user_id.on_delete(), Some("Cascade".to_string()));
        assert_eq!(
            user_id.spec.references.as_ref().unwrap().on_delete,
            Some("CASCADE")
        );
    }

    #[test]
    fn test_multi_dialect_schema() {
        let code = r#"
#[SQLiteTable]
struct SqliteUsers {
    id: i64,
}

#[PostgresTable]
struct PostgresUsers {
    id: i32,
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.table("SqliteUsers", Dialect::SQLite).is_some());
        assert!(result.table("PostgresUsers", Dialect::PostgreSQL).is_some());
    }

    #[test]
    fn test_attr_values_with_defaults() {
        let code = r#"
#[SQLiteTable]
struct Config {
    #[column(default = 42)]
    count: i64,
    #[column(default = "hello")]
    message: String,
}
"#;
        let result = SchemaParser::parse(code);
        let config = result.table("Config", Dialect::SQLite).unwrap();

        let count = config.field("count").unwrap();
        assert_eq!(count.default_value(), Some("42".to_string()));

        let message = config.field("message").unwrap();
        assert_eq!(message.default_value(), Some("\"hello\"".to_string()));
        assert_eq!(message.spec.default, Some("'hello'".to_string()));
    }

    #[test]
    fn test_brace_inside_attribute_string() {
        // P5: `}` inside an attribute string must not truncate the struct.
        let code = r#"
#[SQLiteTable]
struct Docs {
    #[column(default = "{}")]
    payload: String,
    trailing: i64,
}
"#;
        let result = SchemaParser::parse(code);
        let docs = result.table("Docs", Dialect::SQLite).unwrap();
        assert_eq!(docs.fields.len(), 2);
        assert!(docs.field("trailing").is_some());
    }

    #[test]
    fn test_pub_crate_fields_are_kept() {
        // P6: restricted-visibility fields must not be dropped.
        let code = r#"
#[SQLiteTable]
pub struct Users {
    #[column(primary)]
    pub(crate) id: i64,
    pub(in crate::schema) name: String,
    email: String,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert_eq!(users.fields.len(), 3);
    }

    #[test]
    fn test_block_comments_and_derives_between_attrs() {
        // P16: derives, doc comments, and block comments between the table
        // attribute and the struct must not drop the table.
        let code = r#"
#[SQLiteTable]
/* block comment */
#[derive(Debug, Clone)]
/// Doc comment.
struct Users {
    /* another */ id: i64,
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.table("Users", Dialect::SQLite).is_some());
    }

    #[test]
    fn test_path_form_attribute() {
        // P12: `#[drizzle::SQLiteTable]` must be recognized.
        let code = r#"
#[drizzle::SQLiteTable(name = "users")]
struct Users {
    id: i64,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert_eq!(users.spec.name, "users");
    }

    #[test]
    fn test_parse_error_is_loud() {
        let result = SchemaParser::parse("#[SQLiteTable]\nstruct Broken {");
        assert!(result.tables.is_empty());
        assert!(!result.errors.is_empty());
    }

    #[test]
    fn each_file_is_its_own_module() {
        let users = "\u{feff}//! Users.\nuse drizzle::sqlite::prelude::*;\n#[SQLiteTable]\npub struct Users { #[column(primary)] id: i64 }\n";
        let posts = "//! Posts.\nuse super::users::Users;\n#[SQLiteTable]\npub struct Posts { #[column(primary)] id: i64, #[column(references = Users::id)] author: i64 }\n";
        let result = SchemaParser::parse_files([
            ("app/src/schema/users.rs", users),
            ("app/src/schema/posts.rs", posts),
        ]);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.table("Users", Dialect::SQLite).unwrap().path,
            "schema::users::Users"
        );
        assert_eq!(
            result.table("Posts", Dialect::SQLite).unwrap().path,
            "schema::posts::Posts"
        );
    }

    #[test]
    fn a_syntax_error_names_its_file() {
        let result = SchemaParser::parse_files([("src/good.rs", ""), ("src/bad.rs", "struct {")]);
        let errors = result.errors.join("\n");
        assert!(errors.contains("src/bad.rs"), "{errors}");
    }

    #[test]
    fn a_string_that_looks_like_a_doc_comment_is_kept() {
        let code = "#[SQLiteTable(check(expr = r#\"x > 0\n//! kept\n\"#))]\nstruct T { #[column(primary)] x: i64 }";
        let result = SchemaParser::parse(code);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let table = result.table("T", Dialect::SQLite).unwrap();
        assert!(format!("{table:?}").contains("//! kept"), "{table:?}");
    }

    #[test]
    fn same_named_structs_are_told_apart_by_their_module() {
        let code = r#"
mod shop {
    #[PostgresTable(name = "shop_users")]
    pub struct Users { #[column(primary)] pub id: i32 }
    #[PostgresTable]
    pub struct Orders { #[column(primary)] id: i32, #[column(references = Users::id)] buyer: i32 }
}
mod staff {
    #[PostgresTable(name = "staff_users")]
    pub struct Users { #[column(primary)] pub id: i32 }
}
mod audit {
    use crate::staff;
    #[PostgresTable]
    pub struct Entries { #[column(primary)] id: i32, #[column(references = staff::Users::id)] author: i32 }
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let snapshot =
            crate::schema::Snapshot::from_parse_result(&result, Dialect::PostgreSQL, None);
        let crate::schema::Snapshot::Postgres(snapshot) = snapshot else {
            panic!("a PostgreSQL snapshot")
        };
        let mut targets: Vec<_> = snapshot
            .ddl
            .iter()
            .filter_map(|entity| match entity {
                crate::postgres::ddl::PostgresEntity::ForeignKey(key) => {
                    Some((key.table.as_ref(), key.table_to.as_ref()))
                }
                _ => None,
            })
            .collect();
        targets.sort_unstable();
        assert_eq!(
            targets,
            [("entries", "staff_users"), ("orders", "shop_users")]
        );
    }

    #[test]
    fn an_ambiguous_name_is_an_error() {
        let code = r#"
mod a { #[SQLiteTable(name = "a_users")] pub struct Users { #[column(primary)] pub id: i64 } }
mod b { #[SQLiteTable(name = "b_users")] pub struct Users { #[column(primary)] pub id: i64 } }
#[SQLiteTable]
struct Posts { #[column(primary)] id: i64, #[column(references = Users::id)] author: i64 }
"#;
        let errors = SchemaParser::parse(code).errors.join("\n");
        assert!(errors.contains("Users"), "{errors}");
    }

    #[test]
    fn two_items_cannot_have_one_database_name() {
        let code = r#"
#[SQLiteTable(name = "users")]
struct Users { #[column(primary)] id: i64 }
#[SQLiteTable(name = "users")]
struct Accounts { #[column(primary)] id: i64 }
"#;
        let errors = SchemaParser::parse(code).errors.join("\n");
        assert!(errors.contains("users"), "{errors}");
    }

    #[test]
    fn test_cfg_duplicates_first_wins_with_warning() {
        // P11: mutually-exclusive cfg-gated duplicates dedupe
        // deterministically (first definition wins) with a warning when the
        // variants differ.
        let code = r#"
#[cfg(feature = "uuid")]
#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: uuid::Uuid,
}

#[cfg(not(feature = "uuid"))]
#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i64,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert_eq!(users.field("id").unwrap().ty, "uuid::Uuid");
        assert!(
            result.warnings.iter().any(|w| w.contains("duplicate")),
            "expected duplicate warning, got {:?}",
            result.warnings
        );
    }

    #[test]
    fn test_cfg_gated_column_is_included() {
        let code = r#"
#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i64,
    #[cfg(feature = "emails")]
    email: String,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert!(users.field("email").is_some());
    }

    #[test]
    fn test_parse_postgres_index() {
        let code = r#"
#[PostgresIndex(unique, concurrent, method = "gin", where = "name IS NOT NULL")]
struct IdxUsersName(Users::name);
"#;
        let result = SchemaParser::parse(code);
        let idx = result.index("IdxUsersName", Dialect::PostgreSQL).unwrap();
        assert_eq!(idx.dialect, Dialect::PostgreSQL);
        assert!(idx.is_unique());
        assert!(idx.is_concurrent());
        assert_eq!(idx.method().as_deref(), Some("gin"));
        assert_eq!(idx.where_clause().as_deref(), Some("name IS NOT NULL"));
    }

    #[test]
    fn test_parse_sqlite_partial_unique_index() {
        let code = r#"
#[SQLiteIndex(unique, where = "builder IS NULL")]
struct IdxPlanJobs(Jobs::workspace, Jobs::asset, Jobs::kind);
"#;
        let result = SchemaParser::parse(code);
        let idx = result.index("IdxPlanJobs", Dialect::SQLite).unwrap();
        assert!(idx.is_unique());
        assert_eq!(idx.where_clause().as_deref(), Some("builder IS NULL"));
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }

    #[test]
    fn test_parse_postgres_index_where_clause_with_commas() {
        let code = r#"
#[PostgresIndex(where = "coalesce(first_name, last_name) IS NOT NULL")]
struct IdxUsersDisplayName(Users::first_name);
"#;

        let result = SchemaParser::parse(code);
        let idx = result
            .index("IdxUsersDisplayName", Dialect::PostgreSQL)
            .unwrap();

        assert_eq!(
            idx.where_clause().as_deref(),
            Some("coalesce(first_name, last_name) IS NOT NULL")
        );
    }

    #[test]
    fn test_parse_postgres_schema() {
        let code = r#"
#[derive(PostgresSchema)]
struct DbSchema {
    users: Users,
    posts: Posts,
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.schema.is_some());
        let schema = result.schema.unwrap();
        assert_eq!(schema.dialect, Dialect::PostgreSQL);
        assert_eq!(schema.members.len(), 2);
    }

    #[test]
    fn test_dialect_detection() {
        let sqlite_code = r#"
#[SQLiteTable]
struct T { id: i64 }
"#;
        let pg_code = r#"
#[PostgresTable]
struct T { id: i32 }
"#;
        assert_eq!(SchemaParser::parse(sqlite_code).dialect, Dialect::SQLite);
        assert_eq!(SchemaParser::parse(pg_code).dialect, Dialect::PostgreSQL);
    }

    #[test]
    fn test_parse_enums() {
        // P8: enum derives are recognized (derive form is what the macros
        // register — SQLiteEnum / PostgresEnum are derive macros).
        let code = r#"
#[derive(PostgresEnum, Default, Clone)]
enum OrderStatus {
    #[default]
    Pending,
    Shipped,
    Delivered,
}

#[derive(SQLiteEnum, Default)]
enum Role {
    #[default]
    User,
    Admin,
}
"#;
        let result = SchemaParser::parse(code);
        let status = result
            .parsed_enum("OrderStatus", Dialect::PostgreSQL)
            .unwrap();
        assert_eq!(status.variants, vec!["Pending", "Shipped", "Delivered"]);
        assert!(result.parsed_enum("Role", Dialect::SQLite).is_some());
    }

    #[test]
    fn test_parse_views() {
        let code = r#"
#[SQLiteView(definition = "SELECT id FROM users WHERE active = 1")]
struct ActiveUsers {
    id: i64,
}

#[PostgresView(schema = "app", materialized, definition = "SELECT 1 AS one")]
struct Ones {
    one: i32,
}

#[MySQLView(
    DATABASE = "app",
    NAME = "active_accounts",
    DEFINITION = "SELECT id FROM accounts WHERE active = 1",
    ALGORITHM = "TEMPTABLE",
    SECURITY = "INVOKER",
    WITH_CHECK_OPTION = "LOCAL"
)]
struct ActiveAccounts {
    id: u64,
}
"#;
        let result = SchemaParser::parse(code);
        assert!(result.errors.is_empty(), "{:#?}", result.errors);
        let active = result.view("ActiveUsers", Dialect::SQLite).unwrap();
        assert_eq!(
            active.definition.as_deref(),
            Some("SELECT id FROM users WHERE active = 1")
        );
        let ones = result.view("Ones", Dialect::PostgreSQL).unwrap();
        assert!(ones.materialized);
        assert_eq!(ones.schema.as_deref(), Some("app"));
        let accounts = result.view("ActiveAccounts", Dialect::MySQL).unwrap();
        assert_eq!(accounts.sql_name, "active_accounts");
        assert_eq!(accounts.database.as_deref(), Some("app"));
        assert_eq!(accounts.mysql_algorithm, Some(ViewAlgorithm::Temptable));
        assert_eq!(accounts.mysql_sql_security, Some(ViewSqlSecurity::Invoker));
        assert_eq!(accounts.mysql_check_option, Some(ViewCheckOption::Local));
    }

    #[test]
    fn view_errors() {
        for (attribute, expected) in [
            (
                r#"EXISTING, DEFINITION = "SELECT 1""#,
                "an `existing` view takes no `definition`",
            ),
            (
                r#"DEFINITION = "SELECT 1", query(Accounts::id)"#,
                "a view has one `definition` or `query(...)`",
            ),
            ("NAME = \"accounts\"", "a view needs a `definition"),
            // MySQL has these, but nothing renders them.
            (
                r#"EXISTING, DEFINER = "root@localhost""#,
                "unknown MySQL view attribute `DEFINER`",
            ),
        ] {
            let result = SchemaParser::parse(&format!(
                "#[MySQLView({attribute})]\nstruct Accounts {{ id: u64 }}"
            ));
            let errors = result.errors.join("; ");
            assert!(errors.contains(expected), "{attribute}: {errors}");
        }
    }

    #[test]
    fn test_parse_policy() {
        let code = r#"
#[PostgresPolicy(NAME = "user_isolation", AS = "permissive", FOR = "select", TO(authenticated), USING = "user_id = current_user_id()")]
struct UsersPolicy(Users);
"#;
        let result = SchemaParser::parse(code);
        let policy = result.policy("UsersPolicy", Dialect::PostgreSQL).unwrap();
        assert_eq!(policy.table, "Users");
        assert_eq!(policy.sql_name, "user_isolation");
        assert_eq!(policy.as_clause, Some("PERMISSIVE"));
        assert_eq!(policy.for_clause, Some("SELECT"));
        assert_eq!(policy.to, vec!["authenticated"]);
    }

    #[test]
    fn test_std_option_nullability() {
        let code = r#"
#[SQLiteTable]
struct Users {
    email: std::option::Option<String>,
}
"#;
        let result = SchemaParser::parse(code);
        let users = result.table("Users", Dialect::SQLite).unwrap();
        assert!(users.field("email").unwrap().is_nullable());
    }
}
