//! What reads the things that a migration changes.
//!
//! PostgreSQL refuses to drop or retype a column that a view, a policy or a
//! generated column reads, and to drop a view or type that something uses. A
//! snapshot has their SQL as text only, so this looks for names in it. A name
//! that means something else there costs a needless recreation, and only when a
//! migration changes something of that name.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::RenameHints;
use crate::postgres::collection::PostgresDDL;
use crate::postgres::ddl::{Column, Enum, Index, Policy, PrimaryKey, View};
use crate::postgres::grammar::PgTypeCategory;
use crate::postgres::statements::Generator;
use crate::sql_text::{self, STAR, Word};

/// The words of a SQL text, without its comments.
/// A bare name is in lower case, as PostgreSQL reads it.
fn words(sql: &str) -> impl Iterator<Item = Word<'_>> {
    /// The end of the quoted text that starts at `start`, after its quotation
    /// mark, and whether the mark is doubled in it.
    fn quoted_end(bytes: &[u8], start: usize, has_escapes: bool) -> (usize, bool) {
        let quote = bytes[start - 1];
        let mut i = start;
        let mut is_doubled = false;
        while i < bytes.len() {
            if bytes[i] == b'\\' && has_escapes {
                i += 1;
            } else if bytes[i] == quote {
                if bytes.get(i + 1) != Some(&quote) {
                    return (i, is_doubled);
                }
                is_doubled = true;
                i += 1;
            }
            i += 1;
        }
        (bytes.len(), is_doubled)
    }
    let is_in_name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80;
    let after = |from: usize, end: &str| sql[from..].find(end).map_or(sql.len(), |at| from + at);

    let bytes = sql.as_bytes();
    let mut next = 0;
    std::iter::from_fn(move || {
        loop {
            let start = next;
            let b = *bytes.get(start)?;
            next = start + 1;
            return Some(match b {
                _ if b.is_ascii_whitespace() => continue,
                b'-' if bytes.get(next) == Some(&b'-') => {
                    next = after(next, "\n");
                    continue;
                }
                b'/' if bytes.get(next) == Some(&b'*') => {
                    next = (after(next + 1, "*/") + 2).min(bytes.len());
                    continue;
                }
                b'"' => {
                    let (end, is_doubled) = quoted_end(bytes, next, false);
                    let name = &sql[next..end];
                    next = (end + 1).min(bytes.len());
                    Word::Quoted(if is_doubled {
                        name.replace("\"\"", "\"").into()
                    } else {
                        name.into()
                    })
                }
                b'\'' => {
                    let is_escape = start > 0
                        && matches!(bytes[start - 1], b'e' | b'E')
                        && (start == 1 || !is_in_name(bytes[start - 2]));
                    next = (quoted_end(bytes, next, is_escape).0 + 1).min(bytes.len());
                    Word::Literal
                }
                _ if is_in_name(b) => {
                    while bytes.get(next).is_some_and(|b| is_in_name(*b)) {
                        next += 1;
                    }
                    let name = &sql[start..next];
                    if b.is_ascii_digit() || b == b'$' {
                        Word::Literal
                    } else if name.bytes().any(|b| b.is_ascii_uppercase()) {
                        Word::Name(name.to_ascii_lowercase().into())
                    } else {
                        Word::Name(name.into())
                    }
                }
                _ => Word::Other(b.into()),
            });
        }
    })
}

/// The names in the definition of `view`.
fn view_names(view: &View) -> HashSet<Cow<'_, str>> {
    sql_text::names(words(view.definition.as_deref().unwrap_or_default()))
}

/// Whether two columns have the same type but for its length or precision,
/// which leaves the operators on them as they are.
fn has_same_base_type(left: &Column, right: &Column) -> bool {
    let base = |column: &Column| {
        let category = PgTypeCategory::from_sql_type(&column.sql_type);
        let name = column.sql_type.split('(').next().unwrap_or_default();
        let is_custom = matches!(category, PgTypeCategory::Custom | PgTypeCategory::Enum);
        (
            category,
            is_custom.then(|| name.trim_end().to_ascii_lowercase()),
        )
    };
    base(left) == base(right)
        && left.type_schema == right.type_schema
        && left.dimensions == right.dimensions
        && left.collate == right.collate
}

/// Whether PostgreSQL has another key after the migration than `old`.
fn is_replaced_key(old: &PrimaryKey, new: Option<&PrimaryKey>) -> bool {
    new.is_none_or(|new| old.columns != new.columns || old.name != new.name)
}

/// What a migration drops, retypes or gives another meaning, by the names that
/// SQL text has for it.
#[derive(Clone, Default)]
pub(crate) struct Changes<'a> {
    /// Columns by the name of their table, for a text that can read any table.
    columns: HashMap<&'a str, HashSet<&'a str>>,
    /// The same ones by the schema and name of their table, for an expression
    /// that belongs to it. True for one that keeps its base type.
    in_table: HashMap<(&'a str, &'a str), HashMap<&'a str, bool>>,
    /// Tables that get another column.
    grown: HashSet<&'a str>,
    /// Tables whose primary key goes. A view that groups by it needs it.
    rekeyed: HashSet<&'a str>,
    /// Views and tables.
    names: HashSet<&'a str>,
    enums: HashSet<&'a str>,
    /// The name before the migration of each renamed view.
    renamed_views: HashMap<(&'a str, &'a str), &'a str>,
}

impl<'a> Changes<'a> {
    /// What changes from `prev` to `cur`.
    ///
    /// The two have the same names for what `renames` renames. `named` is `cur`
    /// with the names after the renames. A key of `cur` has the name of the one
    /// that it keeps (see `preserve_entity_names`).
    pub(crate) fn between(
        prev: &'a PostgresDDL,
        cur: &'a PostgresDDL,
        renames: &'a RenameHints,
        named: &PostgresDDL,
    ) -> Self {
        fn key(column: &Column) -> (&str, &str, &str) {
            (&column.schema, &column.table, &column.name)
        }
        fn columns_of(ddl: &PostgresDDL) -> HashMap<(&str, &str, &str), &Column> {
            ddl.columns.list().iter().map(|c| (key(c), c)).collect()
        }
        fn tables_of(ddl: &PostgresDDL) -> HashSet<(&str, &str)> {
            let tables = ddl.tables.list().iter();
            tables.map(|table| (&*table.schema, &*table.name)).collect()
        }

        let mut changes = Self::default();
        let enums: Vec<&Enum> = prev
            .enums
            .list()
            .iter()
            .filter(|old| {
                let new = cur.enums.one(&old.schema, &old.name);
                new.is_some_and(|new| {
                    !Generator::enum_values_are_pure_additions(&old.values, &new.values)
                })
            })
            .collect();
        changes.enums.extend(enums.iter().map(|e| &*e.name));

        let (prev_columns, cur_columns) = (columns_of(prev), columns_of(cur));
        let (prev_tables, cur_tables) = (tables_of(prev), tables_of(cur));
        let dropped = prev_tables.difference(&cur_tables);
        changes.names.extend(dropped.map(|(_, table)| *table));
        for old in prev.columns.list() {
            let (schema, table, name) = key(old);
            let is_recreated = enums.iter().any(|e| Generator::column_is_enum(old, e));
            let new = cur_columns.get(&(schema, table, name));
            let is_changed = new.map_or_else(
                // The columns of a dropped table go with it.
                || cur_tables.contains(&(schema, table)),
                |new| Generator::column_is_replaced(old, new),
            );
            if is_recreated || is_changed {
                let is_resized = !is_recreated
                    && new.is_some_and(|new| {
                        !Generator::column_is_dropped(old, new) && has_same_base_type(old, new)
                    });
                changes.add_column((schema, table), name, is_resized);
            }
        }
        for new in cur.columns.list() {
            let (schema, table, name) = key(new);
            if prev_tables.contains(&(schema, table))
                && !prev_columns.contains_key(&(schema, table, name))
            {
                changes.grown.insert(table);
            }
        }
        changes.follow(renames, named);

        // What reads a column in the expression of a generated one.
        for column in prev.columns.list() {
            let table = (&*column.schema, &*column.table);
            let expression = column.generated.as_ref().map(|g| &*g.expression);
            if expression.is_some_and(|sql| changes.are_read_in(table, sql)) {
                changes.add_column(table, &column.name, false);
            }
        }

        for old in prev.pks.list() {
            let table = (&*old.schema, &*old.table);
            let columns = changes.in_table.get(&table);
            let is_column_replaced =
                |name| columns.is_some_and(|columns| columns.get(name) == Some(&false));
            if is_replaced_key(old, cur.pks.for_table(table.0, table.1))
                || old
                    .columns
                    .iter()
                    .any(|column| is_column_replaced(&**column))
            {
                changes.rekeyed.insert(table.1);
                let mut hints = renames.table_renames.iter();
                if let Some(hint) = hints.find(|hint| hint.to == table.1) {
                    changes.rekeyed.insert(&hint.from);
                }
            }
        }
        changes
    }

    fn add_column(&mut self, table: (&'a str, &'a str), name: &'a str, is_resized: bool) {
        self.columns.entry(table.1).or_default().insert(name);
        self.in_table
            .entry(table)
            .or_default()
            .insert(name, is_resized);
    }

    /// Adds the names from before `renames`.
    ///
    /// A view keeps the name of its own column when the one it reads gets
    /// another, so a renamed column counts as changed. Something in `named`
    /// that has the old name of another is what that name means now, but what
    /// PostgreSQL has follows the rename.
    fn follow(&mut self, renames: &'a RenameHints, named: &PostgresDDL) {
        let schema_of = |schema: &'a Option<String>| schema.as_deref().unwrap_or("public");
        for hint in &renames.column_renames {
            self.add_column((schema_of(&hint.schema), &hint.table), &hint.from, false);
        }
        for hint in renames.table_renames.iter().rev() {
            if let Some(columns) = self.columns.get(&*hint.to).cloned() {
                self.columns.entry(&hint.from).or_default().extend(columns);
            }
            if self.grown.contains(&*hint.to) {
                self.grown.insert(&hint.from);
            }
            let schema = schema_of(&hint.schema);
            if named.tables.one(schema, &hint.from).is_some() {
                self.names.insert(&hint.from);
            }
        }
        for hint in &renames.enum_renames {
            let schema = schema_of(&hint.schema);
            if self.enums.contains(&*hint.to) || named.enums.one(schema, &hint.from).is_some() {
                self.enums.insert(&hint.from);
            }
        }
        for hint in &renames.view_renames {
            let schema = schema_of(&hint.schema);
            self.renamed_views.insert((schema, &hint.to), &hint.from);
            if named.views.one(schema, &hint.from).is_some() {
                self.names.insert(&hint.from);
            }
        }
    }

    /// The name that a text from before the migration has for `view`.
    fn old_name(&self, view: &'a View) -> &'a str {
        let name = (&*view.schema, &*view.name);
        self.renamed_views.get(&name).copied().unwrap_or(name.1)
    }

    /// Adds a view that is dropped.
    pub(crate) fn add_view(&mut self, view: &'a View) {
        self.names.insert(&view.name);
        self.names.insert(self.old_name(view));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.columns.is_empty()
            && self.grown.is_empty()
            && self.rekeyed.is_empty()
            && self.names.is_empty()
            && self.enums.is_empty()
    }

    /// Whether SQL with `names` reads one of the changes.
    fn has_any(&self, names: &HashSet<Cow<'_, str>>) -> bool {
        names.iter().any(|name| {
            let name = &**name;
            self.names.contains(name)
                || self.enums.contains(name)
                || self.columns.get(name).is_some_and(|columns| {
                    names.contains(STAR) || columns.iter().any(|column| names.contains(*column))
                })
        })
    }

    /// Whether `expression` names a recreated enum, or a column of its `table`
    /// for which `is_meant` holds.
    fn has_in_table(
        &self,
        table: (&str, &str),
        expression: &str,
        is_meant: impl Fn(bool) -> bool,
    ) -> bool {
        let columns = self.in_table.get(&table);
        if columns.is_none() && self.enums.is_empty() {
            return false;
        }
        let is_changed = |name: &str| {
            let column = columns.and_then(|columns| columns.get(name));
            column.is_some_and(|resized| is_meant(*resized)) || self.enums.contains(name)
        };
        words(expression).any(|word| word.into_name().is_some_and(|name| is_changed(&name)))
    }

    /// Whether `expression`, which belongs to the `table` of this schema and
    /// name, reads one of the changes.
    pub(crate) fn are_read_in(&self, table: (&str, &str), expression: &str) -> bool {
        self.has_in_table(table, expression, |_| true)
    }

    /// Whether PostgreSQL cannot keep `expression`, a check of `table` or a
    /// part of one of its indexes. It can when a column that it reads only gets
    /// another length or precision.
    pub(crate) fn invalidate(&self, table: (&str, &str), expression: &str) -> bool {
        self.has_in_table(table, expression, |is_resized| !is_resized)
    }

    /// Whether PostgreSQL cannot keep an expression or the predicate of `index`.
    pub(crate) fn invalidate_index(&self, index: &Index) -> bool {
        let keys = index.columns.iter().filter(|key| key.is_expression);
        let mut expressions = keys
            .map(|key| &*key.value)
            .chain(index.where_clause.as_deref());
        expressions.any(|sql| self.invalidate((&index.schema, &index.table), sql))
    }

    /// Whether `column` of `table` is dropped or gets another base type.
    pub(crate) fn replace_column(&self, table: (&str, &str), column: &str) -> bool {
        let columns = self.in_table.get(&table);
        columns.is_some_and(|columns| columns.get(column) == Some(&false))
    }

    /// Whether `expression` names a recreated enum.
    pub(crate) fn has_enum_in(&self, expression: &str) -> bool {
        !self.enums.is_empty()
            && words(expression).any(|word| {
                word.into_name()
                    .is_some_and(|name| self.enums.contains(&*name))
            })
    }

    /// Whether `policy` reads one of the changes.
    pub(crate) fn are_read_by(&self, policy: &Policy) -> bool {
        if self.is_empty() {
            return false;
        }
        let table = (&*policy.schema, &*policy.table);
        let expressions = [&policy.using, &policy.with_check];
        expressions
            .into_iter()
            .flatten()
            .any(|sql| self.are_read_in(table, sql) || self.has_any(&sql_text::names(words(sql))))
    }

    /// The `views` that read one of the changes, also through another view.
    /// They count as changed from then on.
    pub(crate) fn add_readers(
        &mut self,
        views: impl IntoIterator<Item = &'a View>,
    ) -> Vec<&'a View> {
        if self.is_empty() {
            return Vec::new();
        }
        let views: Vec<_> = views
            .into_iter()
            .map(|view| (view, view_names(view)))
            .collect();
        let mut readers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, (_, names)) in views.iter().enumerate() {
            for name in names {
                readers.entry(name).or_default().push(index);
            }
        }
        let is_first = |names: &HashSet<Cow<'_, str>>| {
            let has = |tables: &HashSet<&str>| names.iter().any(|name| tables.contains(&**name));
            self.has_any(names)
                || names.contains(STAR) && has(&self.grown)
                || names.contains("group") && has(&self.rekeyed)
        };
        let mut is_found: Vec<bool> = views.iter().map(|(_, names)| is_first(names)).collect();
        let mut waiting: Vec<usize> = (0..views.len()).filter(|index| is_found[*index]).collect();
        while let Some(index) = waiting.pop() {
            let view = views[index].0;
            for name in [&*view.name, self.old_name(view)] {
                for &reader in readers.get(name).into_iter().flatten() {
                    if !std::mem::replace(&mut is_found[reader], true) {
                        waiting.push(reader);
                    }
                }
            }
        }
        let found: Vec<_> = views
            .iter()
            .zip(is_found)
            .filter_map(|((view, _), is_found)| is_found.then_some(*view))
            .collect();
        for view in &found {
            self.add_view(view);
        }
        found
    }

    /// Puts each view that the migration drops before the ones it reads, and
    /// otherwise keeps the order.
    pub(crate) fn order_dropped_views(&self, views: &[&'a View]) -> Vec<&'a View> {
        let mut views = order_views(views, |view| self.old_name(view));
        views.reverse();
        views
    }
}

/// Puts each view after the ones it reads, and otherwise keeps the order.
/// `name_of` is the name that their definitions have for a view.
pub(crate) fn order_views<'v>(
    views: &[&'v View],
    name_of: impl Fn(&'v View) -> &'v str,
) -> Vec<&'v View> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, view) in views.iter().enumerate() {
        by_name.entry(name_of(view)).or_default().push(index);
    }
    let reads: Vec<BTreeSet<usize>> = views
        .iter()
        .enumerate()
        .map(|(index, view)| {
            let definition = view.definition.as_deref().unwrap_or_default();
            let relations = sql_text::relations(words(definition));
            let read = relations.iter().filter_map(|name| by_name.get(&**name));
            read.flatten().copied().filter(|i| *i != index).collect()
        })
        .collect();
    // Views cannot read each other in a circle, but the names could.
    let (ordered, circle) = sql_text::order_by_reads(&reads);
    ordered
        .into_iter()
        .chain(circle)
        .map(|index| views[index])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(name: &'static str, definition: &'static str) -> View {
        let mut view = View::new("public", name);
        view.definition = Some(definition.into());
        view
    }

    fn names_of(views: &[&View]) -> Vec<String> {
        views.iter().map(|view| view.name.to_string()).collect()
    }

    #[test]
    fn words_are_read_as_postgres_does() {
        let of = |sql| {
            let words = words(sql).filter_map(Word::into_name).map(Cow::into_owned);
            words.collect::<Vec<_>>()
        };
        assert_eq!(
            of(r#"Größe > 1e5 AND "A ""b""" = $1 -- don't"#),
            ["größe", "and", r#"A "b""#]
        );
        assert_eq!(
            of(r"a = 'it''s b' AND c = E'\' d' /* 'e */ OR f"),
            ["a", "and", "c", "e", "or", "f"]
        );
        assert_eq!(of(""), [""; 0]);
    }

    #[test]
    fn views_are_found_through_others() {
        let views = [
            view("top", "SELECT total FROM middle"),
            view("middle", "SELECT Amount AS total FROM Items"),
            view("star", r#"SELECT * FROM "items""#),
            view("other", "SELECT id, count(*) FROM items"),
            view("quoted", r#"SELECT "Amount" FROM items"#),
        ];
        let mut changes = Changes::default();
        changes.columns.insert("items", HashSet::from(["amount"]));
        assert_eq!(
            names_of(&changes.add_readers(&views)),
            ["top", "middle", "star"]
        );

        let mut changes = Changes::default();
        assert!(changes.add_readers(&views).is_empty());
        changes.add_view(&views[1]);
        assert_eq!(names_of(&changes.add_readers(&views)), ["top"]);

        // Only `*` has a new column in it.
        let mut changes = Changes::default();
        changes.grown.insert("items");
        assert_eq!(names_of(&changes.add_readers(&views)), ["star"]);
    }

    #[test]
    fn views_follow_the_ones_they_read() {
        let views = [
            view("c", "SELECT x FROM b, a"),
            view("a", "SELECT x FROM t"),
            view("b", "SELECT x FROM a"),
            // An alias can look like another view.
            view("d", "SELECT x AS e FROM t"),
            view("e", "SELECT e FROM d"),
            view("select", r#"SELECT 1 FROM "table""#),
            view("table", r#"SELECT 1 FROM "where""#),
            view("where", "SELECT 1 FROM t"),
            // These look like a circle.
            view("f", "SELECT x FROM t AS g"),
            view("g", "SELECT x FROM f"),
        ];
        assert_eq!(
            names_of(&order_views(&views.iter().collect::<Vec<_>>(), |view| {
                &view.name
            })),
            [
                "a", "b", "c", "d", "e", "where", "table", "select", "f", "g"
            ]
        );
    }
}
