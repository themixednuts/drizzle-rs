//! Referring to a selected expression by its position.

use super::{SQL, SQLChunk, Token};
use crate::SQLParam;
use crate::prelude::{String, Vec};
use smallvec::SmallVec;

impl<'a, V: SQLParam> SQL<'a, V> {
    /// Writes each expression of a GROUP BY or ORDER BY list that binds a
    /// value as its position in the select list of `query`, if it is there:
    /// `GROUP BY 2`.
    ///
    /// The database compares expressions by their text. The two placeholders
    /// of a value that is in the select list and in this one are different
    /// values to it, so it does not find the expression it groups by.
    #[inline(always)]
    pub(crate) fn by_position_in(mut self, query: &Self) -> Self {
        self.use_positions_in(query);
        self
    }

    fn use_positions_in(&mut self, query: &Self) {
        if !self
            .chunks
            .iter()
            .any(|chunk| matches!(chunk, SQLChunk::Param(_)))
        {
            return;
        }
        let Some(selected) = select_list(&query.chunks) else {
            return;
        };
        let elements: Vec<_> = split(&self.chunks)
            .into_iter()
            .map(|element| {
                let end = element
                    .iter()
                    .rposition(|chunk| !is_direction(chunk))
                    .map_or(0, |last| last + 1);
                let (expr, direction) = element.split_at(end);
                (position(&selected, expr), expr, direction)
            })
            .collect();
        if elements.iter().all(|(position, ..)| position.is_none()) {
            return;
        }
        let mut list = SmallVec::new();
        for (index, (position, expr, direction)) in elements.into_iter().enumerate() {
            if index > 0 {
                list.push(SQLChunk::Token(Token::COMMA));
            }
            match position {
                Some(position) => list.push(SQLChunk::Number(position)),
                None => list.extend(expr.iter().cloned()),
            }
            list.extend(direction.iter().cloned());
        }
        self.chunks = list;
    }
}

/// The expressions of the select list of a query, or `None` when it has none
/// that can be counted.
fn select_list<'q, 'a, V: SQLParam>(
    query: &'q [SQLChunk<'a, V>],
) -> Option<Vec<&'q [SQLChunk<'a, V>]>> {
    let mut depth = 0_i32;
    let (mut start, mut end) = (None, None);
    for (index, chunk) in query.iter().enumerate() {
        depth += depth_change(chunk);
        if depth != 0 {
            continue;
        }
        match chunk {
            SQLChunk::Token(Token::SELECT) => (start, end) = (Some(index + 1), None),
            // The other FROM is the one of `IS DISTINCT FROM`.
            SQLChunk::Token(Token::FROM)
                if end.is_none()
                    && !matches!(query[index - 1], SQLChunk::Token(Token::DISTINCT)) =>
            {
                end = Some(index);
            }
            _ => {}
        }
    }
    let list = query.get(start?..end?)?;
    let list = match list {
        [
            SQLChunk::Token(Token::DISTINCT),
            SQLChunk::Token(Token::ON),
            rest @ ..,
        ] => {
            let mut depth = 0_i32;
            let end = rest.iter().position(|chunk| {
                depth += depth_change(chunk);
                depth == 0
            })?;
            &rest[end + 1..]
        }
        [SQLChunk::Token(Token::DISTINCT), list @ ..] => list,
        list => list,
    };
    Some(split(list))
}

/// The position of `expr`, which binds a value, in the select list.
fn position<V: SQLParam>(
    selected: &[&[SQLChunk<'_, V>]],
    expr: &[SQLChunk<'_, V>],
) -> Option<usize> {
    if !expr.iter().any(|chunk| matches!(chunk, SQLChunk::Param(_))) {
        return None;
    }
    let mut position = 0;
    for element in selected {
        // These can be several columns.
        if element.iter().any(|chunk| match chunk {
            SQLChunk::Token(Token::STAR) => element.len() < 3,
            SQLChunk::Table(_) => element.len() < 3,
            SQLChunk::Raw(text) => text.contains([',', '*']) || !is_balanced(text),
            _ => false,
        }) || element.is_empty()
        {
            return None;
        }
        position += 1;
        let element = match element {
            [element @ .., SQLChunk::Token(Token::AS), SQLChunk::Ident(_)] => element,
            element => element,
        };
        if element.len() == expr.len() && element.iter().zip(expr).all(|(a, b)| is_same(a, b)) {
            return Some(position);
        }
    }
    None
}

/// The elements of a list, which commas outside of parentheses separate.
fn split<'q, 'a, V: SQLParam>(list: &'q [SQLChunk<'a, V>]) -> Vec<&'q [SQLChunk<'a, V>]> {
    let mut depth = 0_i32;
    list.split(|chunk| {
        depth += depth_change(chunk);
        depth == 0 && matches!(chunk, SQLChunk::Token(Token::COMMA))
    })
    .collect()
}

const fn depth_change<V: SQLParam>(chunk: &SQLChunk<'_, V>) -> i32 {
    match chunk {
        SQLChunk::Token(Token::LPAREN) => 1,
        SQLChunk::Token(Token::RPAREN) => -1,
        _ => 0,
    }
}

fn is_balanced(text: &str) -> bool {
    text.matches('(').count() == text.matches(')').count()
}

const fn is_direction<V: SQLParam>(chunk: &SQLChunk<'_, V>) -> bool {
    matches!(
        chunk,
        SQLChunk::Token(Token::ASC | Token::DESC | Token::NULLS | Token::FIRST | Token::LAST)
    )
}

fn is_same<V: SQLParam>(a: &SQLChunk<'_, V>, b: &SQLChunk<'_, V>) -> bool {
    match (a, b) {
        (SQLChunk::Token(a), SQLChunk::Token(b)) => a == b,
        (SQLChunk::Ident(a), SQLChunk::Ident(b)) | (SQLChunk::Raw(a), SQLChunk::Raw(b)) => a == b,
        (SQLChunk::Number(a), SQLChunk::Number(b)) => a == b,
        (SQLChunk::Table(a), SQLChunk::Table(b)) => (a.schema, a.name) == (b.schema, b.name),
        (SQLChunk::Column(a), SQLChunk::Column(b)) => (a.table, a.name) == (b.table, b.name),
        (SQLChunk::Param(a), SQLChunk::Param(b)) => {
            a.placeholder == b.placeholder
                && match (&a.value, &b.value) {
                    (Some(a), Some(b)) => {
                        let (mut left, mut right) = (String::new(), String::new());
                        a.write_literal(&mut left) && b.write_literal(&mut right) && left == right
                    }
                    // The one value that is bound to the name later.
                    (None, None) => a.placeholder.name.is_some(),
                    _ => false,
                }
        }
        _ => false,
    }
}
