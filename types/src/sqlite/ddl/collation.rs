use crate::alloc_prelude::*;

/// The name that `SQLite` gives the built-in collation `name`, whatever its
/// case. `None` for a collation that an application registers.
#[must_use]
pub fn built_in_collation(name: &str) -> Option<&'static str> {
    ["BINARY", "NOCASE", "RTRIM"]
        .into_iter()
        .find(|built_in| built_in.eq_ignore_ascii_case(name))
}

/// Renders a collation's name after `COLLATE`: a built-in one as it is, and
/// another in double quotes.
#[must_use]
pub fn collation_sql(name: &str) -> String {
    built_in_collation(name).map_or_else(
        || format!("\"{}\"", name.replace('"', "\"\"")),
        ToOwned::to_owned,
    )
}
