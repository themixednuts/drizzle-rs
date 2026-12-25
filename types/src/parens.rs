//! Parentheses around SQL expressions.

use crate::Dialect;
use crate::alloc_prelude::*;

/// The expression inside the pair of parentheses that encloses the whole of
/// `sql`: `a + b` for `(a + b)`, but `None` for `(a) + (b)`. Parentheses
/// inside string literals and quoted identifiers do not count.
///
/// # Examples
///
/// ```
/// use drizzle_types::{Dialect, parens::strip_parentheses};
///
/// let strip = |sql| strip_parentheses(Dialect::SQLite, sql);
/// assert_eq!(strip("(a || ')')"), Some("a || ')'"));
/// assert_eq!(strip("(a) + (b)"), None);
/// ```
#[must_use]
pub fn strip_parentheses(dialect: Dialect, sql: &str) -> Option<&str> {
    let inner = sql.trim().strip_prefix('(')?;
    let mut depth = 1usize;
    let mut chars = inner.char_indices();
    while let Some((position, ch)) = chars.next() {
        match ch {
            // A doubled quote ends one literal and starts the next, which
            // comes to the same.
            '\'' | '"' | '`' => loop {
                let (_, quoted) = chars.next()?;
                if quoted == '\\' && ch != '`' && dialect == Dialect::MySQL {
                    chars.next();
                } else if quoted == ch {
                    break;
                }
            },
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (position + 1 == inner.len()).then(|| inner[..position].trim());
                }
            }
            _ => {}
        }
    }
    None
}

/// Encloses `sql` in parentheses unless a pair encloses it already.
///
/// # Examples
///
/// ```
/// use drizzle_types::{Dialect, parens::parenthesize};
///
/// assert_eq!(parenthesize(Dialect::SQLite, "(a) + (b)"), "((a) + (b))");
/// assert_eq!(parenthesize(Dialect::SQLite, "(a + b)"), "(a + b)");
/// ```
#[must_use]
pub fn parenthesize(dialect: Dialect, sql: &str) -> Cow<'_, str> {
    let sql = sql.trim();
    if strip_parentheses(dialect, sql).is_some() {
        Cow::Borrowed(sql)
    } else {
        Cow::Owned(format!("({sql})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_enclosed(dialect: Dialect, sql: &str) -> bool {
        strip_parentheses(dialect, sql).is_some()
    }

    #[test]
    fn one_pair_must_enclose_the_expression() {
        for sql in ["(a)", " ((a) + (b)) ", "(')(')", "('it''s )')", "(\")\")"] {
            assert!(is_enclosed(Dialect::SQLite, sql), "{sql}");
        }
        for sql in ["", "a", "(a) + (b)", "(a", "(')", "a (b)"] {
            assert!(!is_enclosed(Dialect::SQLite, sql), "{sql}");
        }
    }

    #[test]
    fn a_backslash_escapes_in_mysql_strings_only() {
        assert!(is_enclosed(Dialect::SQLite, r"('\')"));
        assert!(!is_enclosed(Dialect::MySQL, r"('\')"));
        assert!(is_enclosed(Dialect::MySQL, r"('\')')"));
    }
}
