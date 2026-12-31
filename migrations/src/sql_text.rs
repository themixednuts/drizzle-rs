//! What a SQL text names, for the dialects whose snapshots have views,
//! policies and expressions as text only. Each dialect has its own function
//! that splits a text into [`Word`]s.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};

/// Stands for every column in a set of [`names`].
pub(crate) const STAR: &str = "*";

/// A word of a SQL text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Word<'a> {
    /// A name or keyword.
    Name(Cow<'a, str>),
    /// A name in quotation marks, without them.
    Quoted(Cow<'a, str>),
    /// A string or number.
    Literal,
    Other(char),
}

impl<'a> Word<'a> {
    fn is(&self, keyword: &str) -> bool {
        matches!(self, Self::Name(name) if name.eq_ignore_ascii_case(keyword))
    }

    fn is_one_of(&self, keywords: &[&str]) -> bool {
        keywords.iter().any(|keyword| self.is(keyword))
    }

    const fn name(&self) -> Option<&Cow<'a, str>> {
        match self {
            Self::Name(name) | Self::Quoted(name) => Some(name),
            Self::Literal | Self::Other(_) => None,
        }
    }

    pub(crate) fn into_name(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Name(name) | Self::Quoted(name) => Some(name),
            Self::Literal | Self::Other(_) => None,
        }
    }
}

/// The names in a text, keywords and functions among them, and [`STAR`] where
/// something stands for columns that it does not name.
pub(crate) fn names<'a>(words: impl IntoIterator<Item = Word<'a>>) -> HashSet<Cow<'a, str>> {
    let mut names = HashSet::new();
    // `count(*)` reads no column and `a * b` only those it names.
    let mut may_be_star = false;
    for word in words {
        if word == Word::Other('*') && may_be_star || word.is("natural") {
            names.insert(Cow::Borrowed(STAR));
        }
        may_be_star = match &word {
            Word::Name(_) => word.is_one_of(&["select", "all", "distinct"]),
            Word::Other(character) => matches!(character, '.' | ',' | ')'),
            Word::Quoted(_) | Word::Literal => false,
        };
        names.extend(word.into_name());
    }
    names
}

/// The tables and views that a query reads, without their schema. The names of
/// its own `WITH` queries are not among them.
pub(crate) fn relations<'a>(words: impl IntoIterator<Item = Word<'a>>) -> HashSet<Cow<'a, str>> {
    /// What is between two parentheses, or the whole text.
    #[derive(Clone, Copy, Default)]
    struct Scope {
        /// It has a `SELECT`: `extract(year FROM day)` has not.
        is_query: bool,
        /// It starts with `WITH RECURSIVE`.
        is_recursive: bool,
        /// In a list of relations.
        is_in_from: bool,
        /// Before the name of a relation.
        is_before_relation: bool,
        /// The word before the opening parenthesis.
        before: Option<usize>,
        /// The name of the `WITH` query that this is.
        defines: Option<usize>,
    }

    let words: Vec<_> = words.into_iter().collect();
    let has = |at: usize, character| words.get(at) == Some(&Word::Other(character));
    let mut found = Vec::new();
    let mut defined = HashSet::new();
    let mut outer: Vec<Scope> = Vec::new();
    let mut scope = Scope::default();
    // The word before the parentheses that were closed last.
    let mut before_closed = None;
    let mut defines = None;
    for (at, word) in words.iter().enumerate() {
        let previous = at.checked_sub(1);
        match word {
            Word::Name(_) | Word::Quoted(_) if previous.is_some_and(|at| has(at, '.')) => {
                if scope.is_before_relation && !has(at + 1, '.') {
                    found.push(at);
                    scope.is_before_relation = false;
                }
            }
            Word::Name(name) | Word::Quoted(name) => {
                if word.is("recursive") {
                    scope.is_recursive = previous.is_some_and(|at| words[at].is("with"));
                } else if word.is("select") {
                    scope.is_query = true;
                    scope.is_in_from = false;
                    scope.is_before_relation = false;
                } else if word.is("table") {
                    // `TABLE a` is short for `SELECT * FROM a`.
                    scope.is_before_relation = true;
                } else if word.is("from") {
                    let is_operator = previous.is_some_and(|at| words[at].is("distinct"));
                    if scope.is_query && !is_operator {
                        scope.is_in_from = true;
                        scope.is_before_relation = true;
                    }
                } else if scope.is_in_from && word.is_one_of(&["join", "straight_join"]) {
                    scope.is_before_relation = true;
                } else if word.is_one_of(&[
                    "where",
                    "group",
                    "having",
                    "window",
                    "order",
                    "limit",
                    "offset",
                    "fetch",
                    "union",
                    "intersect",
                    "except",
                ]) {
                    scope.is_in_from = false;
                    scope.is_before_relation = false;
                } else if word.is("as") {
                    let name = previous.and_then(|previous| {
                        let at = if has(previous, ')') {
                            before_closed?
                        } else {
                            previous
                        };
                        words[at].name().map(|_| at)
                    });
                    let is_modifier = |word: &&Word| word.is_one_of(&["not", "materialized"]);
                    let rest = &words[at + 1..];
                    let body = at + 1 + rest.iter().take_while(is_modifier).count();
                    defines = name.filter(|_| !scope.is_in_from).map(|name| (body, name));
                } else if scope.is_before_relation
                    && !word.is_one_of(&["only", "lateral"])
                    && !has(at + 1, '.')
                {
                    if !defined.contains(name) {
                        found.push(at);
                    }
                    scope.is_before_relation = false;
                }
            }
            Word::Other(',') => scope.is_before_relation = scope.is_in_from,
            Word::Other('(') => {
                let query = defines
                    .take_if(|(body, _)| *body == at)
                    .map(|(_, name)| name);
                // A recursive query can read itself.
                if scope.is_recursive {
                    defined.extend(query.and_then(|name| words[name].name()));
                }
                outer.push(scope);
                scope = Scope {
                    is_query: false,
                    is_recursive: false,
                    is_in_from: scope.is_before_relation,
                    is_before_relation: scope.is_before_relation,
                    before: previous,
                    defines: query,
                };
            }
            Word::Other(')') => {
                // From now on its name is not that of a view.
                defined.extend(scope.defines.and_then(|name| words[name].name()));
                before_closed = scope.before;
                scope = outer.pop().unwrap_or_default();
                scope.is_before_relation = false;
            }
            Word::Other(_) | Word::Literal => {}
        }
    }
    drop(defined);
    let found: HashSet<_> = found.into_iter().collect();
    let words = words.into_iter().enumerate();
    words
        .filter(|(at, _)| found.contains(at))
        .filter_map(|(_, word)| word.into_name())
        .collect()
}

/// Puts each item after those that it reads, and otherwise keeps the order.
/// `reads` has the indexes of the items that each one reads. The second list has
/// the items that read each other in a circle, and those that read them.
pub(crate) fn order_by_reads(reads: &[BTreeSet<usize>]) -> (Vec<usize>, Vec<usize>) {
    let mut readers = vec![Vec::new(); reads.len()];
    let mut missing: Vec<usize> = reads.iter().map(BTreeSet::len).collect();
    for (index, reads) in reads.iter().enumerate() {
        for &read in reads {
            readers[read].push(index);
        }
    }
    let mut ready: BTreeSet<usize> = (0..reads.len()).filter(|i| missing[*i] == 0).collect();
    let mut ordered = Vec::with_capacity(reads.len());
    while let Some(index) = ready.pop_first() {
        ordered.push(index);
        for &reader in &readers[index] {
            missing[reader] -= 1;
            if missing[reader] == 0 {
                ready.insert(reader);
            }
        }
    }
    let circle = (0..reads.len()).filter(|i| missing[*i] > 0).collect();
    (ordered, circle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enough of a tokenizer for the queries below.
    fn words(sql: &str) -> Vec<Word<'_>> {
        let is_name = |c: char| c.is_alphanumeric() || c == '_';
        let mut words = Vec::new();
        let mut rest = sql.trim_start();
        while let Some(first) = rest.chars().next() {
            let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            let end = end.max(first.len_utf8());
            words.push(if first.is_ascii_digit() {
                Word::Literal
            } else if is_name(first) {
                Word::Name(rest[..end].into())
            } else {
                Word::Other(first)
            });
            rest = rest[end..].trim_start();
        }
        words
    }

    fn sorted(names: HashSet<Cow<'_, str>>) -> String {
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort();
        names.join(" ")
    }

    #[test]
    fn relations_are_the_tables_and_views_of_a_query() {
        let of = |sql| sorted(relations(words(sql)));
        assert_eq!(
            of(
                "SELECT a, (SELECT max(b) FROM c) AS d FROM (SELECT e FROM f WHERE g) h, i AS x \
                JOIN j ON k = l, m WHERE n ORDER BY o"
            ),
            "c f i j m"
        );
        assert_eq!(
            of("SELECT a FROM ((b x JOIN c y USING (d, e)) JOIN s.f ON g)"),
            "b c f"
        );
        assert_eq!(
            of("SELECT a IS DISTINCT FROM b, extract(year FROM c), (SELECT 1 FROM d) FROM ONLY e"),
            "d e"
        );
        assert_eq!(
            of("SELECT 1 FROM a, LATERAL (SELECT 2 FROM b WHERE a.x) c, d"),
            "a b d"
        );
        assert_eq!(of("SELECT a FROM b UNION SELECT c, d FROM e, f"), "b e f");
        assert_eq!(of("TABLE a UNION TABLE s.b"), "a b");
    }

    #[test]
    fn a_with_query_is_no_relation_after_it() {
        let of = |sql| sorted(relations(words(sql)));
        assert_eq!(
            of(
                "WITH a AS (SELECT 1 FROM b), c (x, y) AS NOT MATERIALIZED (SELECT 1 FROM a, d) \
                SELECT 1 FROM a, c, s.a, e"
            ),
            "a b d e"
        );
        // This reads the view.
        assert_eq!(of("WITH a AS (SELECT 1 FROM a) SELECT 1 FROM a"), "a");
        // And this itself.
        assert_eq!(
            of("WITH RECURSIVE a AS (SELECT 1 FROM b JOIN a) SELECT 1 FROM a"),
            "b"
        );
    }

    #[test]
    fn names_have_a_star_for_unnamed_columns() {
        let of = |sql| sorted(names(words(sql)));
        assert_eq!(of("count(*) + a * 2"), "a count");
        assert_eq!(of("SELECT * FROM a"), "* FROM SELECT a");
        assert_eq!(
            of("SELECT b FROM a NATURAL JOIN c"),
            "* FROM JOIN NATURAL SELECT a b c"
        );
    }

    #[test]
    fn items_follow_the_ones_they_read() {
        let reads = |reads: &[&[usize]]| {
            order_by_reads(
                &reads
                    .iter()
                    .map(|r| r.iter().copied().collect())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            reads(&[&[2, 1], &[], &[1], &[]]),
            (vec![1, 2, 0, 3], vec![])
        );
        assert_eq!(reads(&[&[1], &[0], &[], &[0]]), (vec![2], vec![0, 1, 3]));
    }
}
