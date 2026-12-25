//! Which item a path in the schema source names.
//!
//! An item is known by its path in the parsed files, such as `auth::Users`,
//! so two modules can each have a `Users`. The parser follows `use`
//! declarations as far as it sees them. What a path names is settled by the
//! end of the path alone when only one item matches it, since the files may
//! be a part of the crate.

use syn::ext::IdentExt;
use syn::{Ident, UseTree};

/// `module` and `name` as one path.
pub(super) fn join(module: &str, name: &str) -> String {
    if module.is_empty() {
        name.to_owned()
    } else {
        format!("{module}::{name}")
    }
}

/// The module and the name of a path.
pub(crate) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once("::").unwrap_or(("", path))
}

/// `ident` without the `r#` of a raw identifier.
pub(super) fn ident_text(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// `path` as it is written, without `r#` and generic arguments.
pub(super) fn path_text(path: &syn::Path) -> String {
    let segments = path.segments.iter().map(|part| ident_text(&part.ident));
    segments.collect::<Vec<_>>().join("::")
}

/// A name that a `use` declaration brings into a module.
struct Import {
    module: String,
    /// `None` for `use path::*`.
    name: Option<String>,
    path: String,
}

/// The `use` declarations of the parsed files.
#[derive(Default)]
pub(super) struct Imports(Vec<Import>);

/// What a path names.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Named<'a> {
    Item(&'a str),
    /// One of several items with that name.
    Several(Vec<&'a str>),
    /// Nothing in the parsed files.
    Unknown,
}

impl Imports {
    /// Adds the declaration `use tree;` of `module`.
    pub(super) fn add(&mut self, module: &str, tree: &UseTree) {
        self.add_tree(module, "", tree);
    }

    fn add_tree(&mut self, module: &str, prefix: &str, tree: &UseTree) {
        let (name, path) = match tree {
            UseTree::Path(path) => {
                return self.add_tree(module, &join(prefix, &ident_text(&path.ident)), &path.tree);
            }
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.add_tree(module, prefix, tree);
                }
                return;
            }
            UseTree::Name(name) if name.ident == "self" => {
                (Some(split(prefix).1.to_owned()), prefix.to_owned())
            }
            UseTree::Name(name) => {
                let name = ident_text(&name.ident);
                let path = join(prefix, &name);
                (Some(name), path)
            }
            UseTree::Rename(rename) => {
                let name = ident_text(&rename.rename);
                (Some(name), join(prefix, &ident_text(&rename.ident)))
            }
            UseTree::Glob(_) => (None, prefix.to_owned()),
        };
        self.0.push(Import {
            module: module.to_owned(),
            name,
            path,
        });
    }

    /// Which of `items` the code in `module` means by `path`.
    pub(super) fn resolve<'a>(&self, items: &'a [String], module: &str, path: &str) -> Named<'a> {
        if let Some(item) = self.find(items, module, path, 8) {
            return Named::Item(item);
        }
        let name = split(path).1;
        let named: Vec<&str> = items
            .iter()
            .map(String::as_str)
            .filter(|item| split(item).1 == name)
            .collect();
        match named[..] {
            [] => Named::Unknown,
            [item] => Named::Item(item),
            _ => longest_match(named.iter().copied(), path)
                .map_or(Named::Several(named), Named::Item),
        }
    }

    /// Follows modules and at most `steps` imports.
    fn find<'a>(
        &self,
        items: &'a [String],
        module: &str,
        path: &str,
        steps: usize,
    ) -> Option<&'a str> {
        let (module, path) = absolute(module, path)?;
        let full = join(module, path);
        if let Some(item) = items.iter().find(|item| **item == full) {
            return Some(item);
        }
        let steps = steps.checked_sub(1)?;
        let (first, rest) = path
            .split_once("::")
            .map_or((path, None), |(first, rest)| (first, Some(rest)));
        let imports = self.0.iter().filter(|import| import.module == module);
        for import in imports {
            let target = match &import.name {
                None => join(&import.path, path),
                Some(name) if name == first => {
                    rest.map_or_else(|| import.path.clone(), |rest| join(&import.path, rest))
                }
                Some(_) => continue,
            };
            // `use auth::Users;` names itself.
            if target == path {
                continue;
            }
            let found = self.find(items, module, &target, steps);
            // `use drizzle::prelude::*` brings in no table of the root.
            let is_named = |item: &&str| import.name.is_some() || item.contains("::");
            let by_end =
                || longest_match(items.iter().map(String::as_str), &target).filter(is_named);
            if let Some(item) = found.or_else(by_end) {
                return Some(item);
            }
        }
        // A name that the module in the path imports itself.
        let (inner, name) = split(&full);
        (inner != module)
            .then(|| self.find(items, inner, name, steps))
            .flatten()
    }
}

/// Resolves the `crate`, `self` and `super` that `path` starts with. `None`
/// when it leaves the parsed files.
fn absolute<'a>(module: &'a str, path: &'a str) -> Option<(&'a str, &'a str)> {
    let (first, rest) = path.split_once("::").unwrap_or((path, ""));
    match first {
        "crate" => Some(("", rest)),
        "self" => absolute(module, rest),
        "super" if module.is_empty() => None,
        "super" => absolute(split(module).0, rest),
        _ => Some((module, path)),
    }
}

/// The item whose path shares the longest end with `path`: one of the two
/// ends with all of the other. `None` when two items match as well.
fn longest_match<'a>(items: impl IntoIterator<Item = &'a str>, path: &str) -> Option<&'a str> {
    let is_prefix = |part: &&str| matches!(*part, "crate" | "self" | "super");
    let wanted: Vec<_> = path.split("::").skip_while(is_prefix).collect();
    let shared = |item: &str| {
        let parts = item.rsplit("::");
        let shared = parts.clone().zip(wanted.iter().rev());
        let shared = shared.take_while(|(a, b)| a == *b).count();
        (shared == wanted.len().min(parts.count())).then_some(shared)
    };
    let mut matches: Vec<_> = items
        .into_iter()
        .filter_map(|item| Some((shared(item)?, item)))
        .collect();
    matches.sort_by_key(|(shared, _)| std::cmp::Reverse(*shared));
    match matches[..] {
        [(_, item)] => Some(item),
        [(most, item), (next, _), ..] if most > next => Some(item),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(uses: &[(&str, &str)], module: &str, path: &str) -> String {
        let items = ["auth::Users", "app::Users", "app::Posts", "app::api::Keys"];
        let items = items.map(str::to_owned);
        let mut imports = Imports::default();
        for (module, tree) in uses {
            imports.add(module, &syn::parse_str(tree).unwrap());
        }
        match imports.resolve(&items, module, path) {
            Named::Item(item) => item.to_owned(),
            Named::Several(items) => items.join(" or "),
            Named::Unknown => "unknown".to_owned(),
        }
    }

    #[test]
    fn paths_follow_modules_and_imports() {
        for (uses, module, path, item) in [
            // In the module, then by its path.
            (&[][..], "auth", "Users", "auth::Users"),
            (&[], "app", "Users", "app::Users"),
            (&[], "", "auth::Users", "auth::Users"),
            (&[], "app::api", "super::Users", "app::Users"),
            (&[], "app", "crate::auth::Users", "auth::Users"),
            (&[], "app", "self::api::Keys", "app::api::Keys"),
            // The files may be a part of the crate.
            (&[], "app", "crate::schema::auth::Users", "auth::Users"),
            (&[], "", "crate::db::Posts", "app::Posts"),
            // Imports.
            (
                &[("app", "super::auth")],
                "app",
                "auth::Users",
                "auth::Users",
            ),
            (&[("", "auth::Users")], "", "Users", "auth::Users"),
            (
                &[("", "auth::{self, Users as Admins}")],
                "",
                "Admins",
                "auth::Users",
            ),
            (&[("", "crate::schema::app::*")], "", "Users", "app::Users"),
            (
                &[("app::api", "drizzle::prelude::*")],
                "app::api",
                "Users",
                "auth::Users or app::Users",
            ),
            (&[("", "app::*")], "", "Users", "app::Users"),
            (
                &[("app::api", "super::*")],
                "app::api",
                "Users",
                "app::Users",
            ),
            // A module's own imports.
            (&[("db", "crate::auth::*")], "", "db::Users", "auth::Users"),
            // Nothing decides.
            (&[], "", "Users", "auth::Users or app::Users"),
            (&[], "", "Tags", "unknown"),
            // An import cycle ends.
            (
                &[("", "a::Tags"), ("a", "crate::Tags")],
                "",
                "Tags",
                "unknown",
            ),
        ] {
            assert_eq!(resolve(uses, module, path), item, "{path} in `{module}`");
        }
    }
}
