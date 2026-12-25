//! The value of `default`: a Rust expression that stands for an SQL one.

use std::ops::RangeInclusive;

use super::variant_label;
use drizzle_types::Dialect;
use syn::{BinOp, Error, Expr, ExprBinary, ExprUnary, Lit, Result, UnOp};

/// The value of a column's `default`.
#[derive(Clone, Debug)]
pub struct ColumnDefault {
    /// The value as it is written.
    pub expr: Expr,
    /// The SQL written after `DEFAULT`.
    ///
    /// String literals become SQL string literals. Other expressions keep
    /// their meaning, so `default = CURRENT_TIMESTAMP` and `default = now()`
    /// are not quoted.
    pub sql: String,
}

/// A `default` that is a literal.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Literal {
    Text(String),
    Integer(i128),
    Fraction(Fraction),
    Bool(bool),
    Bytes(Vec<u8>),
}

/// A number with a point or an exponent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fraction {
    pub value: f64,
    /// The integer that the databases round it to.
    pub rounded: i128,
}

impl Fraction {
    /// Reads decimal digits; an `f64` has not enough of them to say how an
    /// `i64` is rounded.
    fn parse(digits: &str) -> Option<Self> {
        let value: f64 = digits.parse().ok()?;
        let exact = || {
            let (integer, fraction) = digits.split_once('.')?;
            let is_up = matches!(fraction.bytes().next(), Some(b'5'..=b'9'));
            let integer = integer.trim_start_matches(['-', '+']).parse::<i128>().ok();
            let is_plain = fraction.bytes().all(|byte| byte.is_ascii_digit());
            let rounded = integer.filter(|_| is_plain)? + i128::from(is_up);
            Some(if digits.starts_with('-') {
                -rounded
            } else {
                rounded
            })
        };
        let rounded = exact().unwrap_or_else(|| value.round() as i128);
        Some(Self { value, rounded })
    }
}

/// The numbers that a column holds.
#[derive(Clone, Debug)]
pub(super) enum NumberRange {
    Integers(RangeInclusive<i128>),
    Fractions(RangeInclusive<f64>),
}

impl NumberRange {
    /// Whether the literal is one of these numbers. The databases round a
    /// fraction to an integer.
    pub fn contains(&self, literal: &Literal) -> bool {
        match (self, literal) {
            (Self::Integers(range), Literal::Integer(value)) => range.contains(value),
            (Self::Integers(range), Literal::Fraction(value)) => range.contains(&value.rounded),
            (Self::Fractions(range), Literal::Integer(value)) => range.contains(&(*value as f64)),
            (Self::Fractions(range), Literal::Fraction(value)) => range.contains(&value.value),
            (_, Literal::Text(_) | Literal::Bool(_) | Literal::Bytes(_)) => false,
        }
    }
}

/// The largest value that is rounded to a number with so many digits, `scale`
/// of them after the point.
pub(super) fn digits_max(digits: i32, scale: i32) -> f64 {
    let end = 10_f64.powi(digits - scale) - 0.5 * 10_f64.powi(-scale);
    // Of more digits, an `f64` does not know the last.
    if digits > 15 { end } else { end.next_down() }
}

impl ColumnDefault {
    /// The value, if it is a literal.
    pub(super) fn literal(&self) -> Option<Literal> {
        literal(&self.expr)
    }

    pub fn new(expr: Expr, dialect: Dialect) -> Result<Self> {
        let mut sql = render(&expr, dialect)?;
        let is_bare = match dialect {
            // SQLite takes a literal, one of three keywords or an expression
            // in parentheses.
            Dialect::SQLite => {
                matches!(expr, Expr::Lit(_))
                    || ["CURRENT_TIME", "CURRENT_DATE", "CURRENT_TIMESTAMP"]
                        .iter()
                        .any(|keyword| keyword.eq_ignore_ascii_case(&sql))
            }
            // PostgreSQL's grammar has these after DEFAULT only in
            // parentheses.
            Dialect::PostgreSQL => !matches!(
                ungrouped(&expr),
                Expr::Unary(ExprUnary {
                    op: UnOp::Not(_),
                    ..
                }) | Expr::Binary(ExprBinary {
                    op: BinOp::And(_) | BinOp::Or(_),
                    ..
                })
            ),
            // `canonical_default` adds MySQL's, which depend on the column.
            Dialect::MySQL => true,
        };
        if !is_bare {
            sql = drizzle_types::parens::parenthesize(dialect, &sql).into_owned();
        }
        Ok(Self { expr, sql })
    }

    /// The variant the default names, when the column holds an enum: a string
    /// literal (`"High"`), the last segment of a path with a type in front
    /// (`Level::High`) or the variant's number. A path of one segment stays SQL
    /// (`CURRENT_TIMESTAMP`).
    pub fn variant(&self) -> Option<String> {
        if let Some(Literal::Integer(number)) = self.literal() {
            return Some(number.to_string());
        }
        match &self.expr {
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(label) => Some(label.value()),
                _ => None,
            },
            Expr::Path(path)
                if path.qself.is_none()
                    && path.path.segments.len() > 1
                    && path.path.segments.iter().all(|s| s.arguments.is_none()) =>
            {
                path.path
                    .segments
                    .last()
                    .map(|segment| variant_label(&segment.ident))
            }
            _ => None,
        }
    }
}

fn literal(expr: &Expr) -> Option<Literal> {
    match expr {
        Expr::Paren(expr) => literal(&expr.expr),
        Expr::Group(expr) => literal(&expr.expr),
        Expr::Unary(expr) if matches!(expr.op, UnOp::Neg(_)) => match literal(&expr.expr)? {
            Literal::Integer(value) => Some(Literal::Integer(-value)),
            Literal::Fraction(Fraction { value, rounded }) => Some(Literal::Fraction(Fraction {
                value: -value,
                rounded: -rounded,
            })),
            Literal::Text(_) | Literal::Bool(_) | Literal::Bytes(_) => None,
        },
        Expr::Lit(expr) => match &expr.lit {
            Lit::Str(value) => Some(Literal::Text(value.value())),
            Lit::Char(value) => Some(Literal::Text(value.value().to_string())),
            Lit::Int(value) => number(value.base10_digits()),
            Lit::Float(value) => Fraction::parse(value.base10_digits()).map(Literal::Fraction),
            Lit::Bool(value) => Some(Literal::Bool(value.value())),
            Lit::Byte(value) => Some(Literal::Integer(value.value().into())),
            Lit::ByteStr(value) => Some(Literal::Bytes(value.value())),
            _ => None,
        },
        _ => None,
    }
}

/// The decimal number in `text`, which may have a fraction and an exponent.
pub(super) fn number(text: &str) -> Option<Literal> {
    if let Ok(value) = text.parse() {
        return Some(Literal::Integer(value));
    }
    let is_digits = |text: &str| {
        text.bytes()
            .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte))
    };
    let value = Fraction::parse(text).filter(|_| is_digits(text));
    value.map(Literal::Fraction)
}

fn ungrouped(expr: &Expr) -> &Expr {
    match expr {
        Expr::Group(group) => ungrouped(&group.expr),
        expr => expr,
    }
}

/// Renders the operand of an operator, in parentheses where SQL would group
/// it in another way than Rust: the languages order their operators
/// differently, and `--` starts a comment.
fn render_operand(
    operand: &Expr,
    is_bare: impl Fn(&BinOp) -> bool,
    dialect: Dialect,
) -> Result<String> {
    let sql = render(operand, dialect)?;
    let is_bare = match ungrouped(operand) {
        Expr::Binary(binary) => is_bare(&binary.op),
        Expr::Unary(_) => false,
        _ => true,
    };
    Ok(if is_bare { sql } else { format!("({sql})") })
}

/// Whether both languages have the operators in the same order.
const fn is_arithmetic(operator: &BinOp) -> bool {
    matches!(
        operator,
        BinOp::Add(_) | BinOp::Sub(_) | BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_)
    )
}

/// Renders the expression as SQL.
fn render(expr: &Expr, dialect: Dialect) -> Result<String> {
    match expr {
        Expr::Lit(expr) => render_literal(&expr.lit, dialect),
        Expr::Path(expr) => {
            if expr.qself.is_some()
                || expr
                    .path
                    .segments
                    .iter()
                    .any(|segment| !segment.arguments.is_empty())
            {
                return Err(unsupported(expr));
            }
            Ok(expr
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("."))
        }
        Expr::Call(expr) => {
            let function = render(&expr.func, dialect)?;
            let arguments = expr
                .args
                .iter()
                .map(|argument| render(argument, dialect))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            Ok(format!("{function}({arguments})"))
        }
        Expr::MethodCall(expr) if expr.turbofish.is_none() => {
            let receiver = render(&expr.receiver, dialect)?;
            let arguments = expr
                .args
                .iter()
                .map(|argument| render(argument, dialect))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            let method = &expr.method;
            Ok(format!("{receiver}.{method}({arguments})"))
        }
        Expr::Paren(expr) => Ok(format!("({})", render(&expr.expr, dialect)?)),
        Expr::Group(expr) => render(&expr.expr, dialect),
        Expr::Unary(expr) => {
            let operator = match expr.op {
                UnOp::Neg(_) => "-",
                UnOp::Not(_) => "NOT ",
                _ => return Err(unsupported(expr)),
            };
            let operand = render_operand(&expr.expr, |_| false, dialect)?;
            Ok(format!("{operator}{operand}"))
        }
        Expr::Binary(expr) => {
            let operator = match expr.op {
                BinOp::Add(_) => "+",
                BinOp::Sub(_) => "-",
                BinOp::Mul(_) => "*",
                BinOp::Div(_) => "/",
                BinOp::Rem(_) => "%",
                BinOp::And(_) => "AND",
                BinOp::Or(_) => "OR",
                BinOp::BitXor(_) => "^",
                BinOp::BitAnd(_) => "&",
                BinOp::BitOr(_) => "|",
                BinOp::Shl(_) => "<<",
                BinOp::Shr(_) => ">>",
                BinOp::Eq(_) => "=",
                BinOp::Lt(_) => "<",
                BinOp::Le(_) => "<=",
                BinOp::Ne(_) => "<>",
                BinOp::Ge(_) => ">=",
                BinOp::Gt(_) => ">",
                _ => return Err(unsupported(expr)),
            };
            let is_bare = |inner: &BinOp| {
                is_arithmetic(&expr.op) && is_arithmetic(inner)
                    || matches!(
                        (expr.op, inner),
                        (BinOp::And(_), BinOp::And(_)) | (BinOp::Or(_), BinOp::Or(_))
                    )
            };
            let left = render_operand(&expr.left, is_bare, dialect)?;
            let right = render_operand(&expr.right, is_bare, dialect)?;
            Ok(format!("{left} {operator} {right}"))
        }
        Expr::Tuple(expr) => {
            let elements = expr
                .elems
                .iter()
                .map(|element| render(element, dialect))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            Ok(format!("({elements})"))
        }
        _ => Err(unsupported(expr)),
    }
}

fn render_literal(literal: &Lit, dialect: Dialect) -> Result<String> {
    match literal {
        Lit::Str(value) => Ok(format!("'{}'", escape_string(&value.value(), dialect))),
        Lit::Char(value) => Ok(format!(
            "'{}'",
            escape_string(&value.value().to_string(), dialect)
        )),
        Lit::Int(value) => Ok(value.base10_digits().to_string()),
        Lit::Float(value) => Ok(value.base10_digits().to_string()),
        Lit::Bool(value) => match dialect {
            Dialect::SQLite => Ok(i8::from(value.value()).to_string()),
            Dialect::PostgreSQL | Dialect::MySQL => {
                Ok(if value.value() { "TRUE" } else { "FALSE" }.to_string())
            }
        },
        Lit::Byte(value) if dialect == Dialect::MySQL => Ok(value.value().to_string()),
        Lit::ByteStr(value) if dialect == Dialect::MySQL => Ok(format!(
            "X'{}'",
            value
                .value()
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<String>()
        )),
        _ => Err(Error::new_spanned(
            literal,
            "unsupported DEFAULT literal for this SQL dialect",
        )),
    }
}

fn escape_string(value: &str, dialect: Dialect) -> String {
    let value = if dialect == Dialect::MySQL {
        value.replace('\\', "\\\\")
    } else {
        value.to_string()
    };
    value.replace('\'', "''")
}

fn unsupported(expr: impl quote::ToTokens) -> Error {
    Error::new_spanned(
        expr,
        "unsupported DEFAULT expression; use a literal, SQL keyword, function call, or SQL operator expression",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str, dialect: Dialect) -> String {
        ColumnDefault::new(syn::parse_str(source).unwrap(), dialect)
            .unwrap()
            .sql
    }

    #[test]
    fn distinguishes_strings_from_sql_expressions() {
        assert_eq!(parse(r#""guest""#, Dialect::PostgreSQL), "'guest'");
        assert_eq!(
            parse("CURRENT_TIMESTAMP", Dialect::SQLite),
            "CURRENT_TIMESTAMP"
        );
        assert_eq!(parse("now()", Dialect::PostgreSQL), "now()");
        assert_eq!(
            parse(r#"strftime("%s", "now")"#, Dialect::SQLite),
            "(strftime('%s', 'now'))"
        );
    }

    #[test]
    fn groups_operators_as_rust_does() {
        let cases = [
            ("1 + 2 * 3", "1 + 2 * 3"),
            ("a | b & c", "a | (b & c)"),
            ("!a == b", "(NOT a) = b"),
            ("--5", "-(-5)"),
            ("a - (b - c)", "a - (b - c)"),
            ("a && b && c", "(a AND b AND c)"),
            ("a && b || c", "((a AND b) OR c)"),
            ("!a", "(NOT a)"),
        ];
        for (source, sql) in cases {
            assert_eq!(parse(source, Dialect::PostgreSQL), sql);
        }
    }

    #[test]
    fn applies_dialect_literal_rules() {
        assert_eq!(parse("true", Dialect::SQLite), "1");
        assert_eq!(parse("true", Dialect::PostgreSQL), "TRUE");
        assert_eq!(parse("b\"hi\"", Dialect::MySQL), "X'6869'");
        assert_eq!(parse(r#""it's""#, Dialect::MySQL), "'it''s'");
    }
}
