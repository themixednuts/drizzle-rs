//! Free functions that render single SQL clauses (`SELECT ...`,
//! `WHERE ...`, `LIMIT ...`, `UNION`, ...).
//!
//! Dialect builders assemble statements from these. They do no type or
//! scope checking beyond their bounds; prefer the builders in application
//! code.
//!
//! # Examples
//!
//! ```
//! use drizzle_core::SQL;
//! use drizzle_core::helpers::{from, limit, select};
//! # use drizzle_core::{Dialect, SQLParam, SQLiteDialect};
//! # use std::borrow::Cow;
//! # #[derive(Debug, Clone, PartialEq)]
//! # struct Value(i64);
//! # impl SQLParam for Value {
//! #     const DIALECT: Dialect = Dialect::SQLite;
//! #     type DialectMarker = SQLiteDialect;
//! # }
//! # impl From<Value> for Cow<'_, Value> {
//! #     fn from(value: Value) -> Self { Cow::Owned(value) }
//! # }
//!
//! let sql: SQL<'_, Value> = select(SQL::ident("id"))
//!     .append(from(SQL::ident("users")))
//!     .append(limit(10));
//! assert_eq!(sql.sql(), r#"SELECT "id" FROM "users" LIMIT 10"#);
//! ```

use crate::prelude::{Vec, vec};
use crate::{
    PaginationArg, SQL, SQLChunk, SQLModel, SQLSchemaType, SQLTable, ToSQL, Token,
    builder::OffsetAllowed,
    expr::Expr,
    traits::{SQLParam, columns_in},
    types::BooleanLike,
};

/// The `LIMIT` MySQL renders before an `OFFSET` that has no limit of its own.
///
/// MySQL has no bare `OFFSET`. Its manual suggests `18446744073709551615`
/// (`u64::MAX`) for "every remaining row", but for a `UNION` MySQL adds the
/// offset to the limit, and `u64::MAX + offset` wraps: the query returns no
/// rows (MySQL 8.0 and 8.4). `i64::MAX` is just as unbounded in practice and
/// leaves room for any offset.
#[doc(hidden)]
pub const MYSQL_UNBOUNDED_LIMIT: &str = "9223372036854775807";

/// Renders `SELECT <columns>`.
///
/// When `columns` is empty and a table follows in `FROM`, rendering expands
/// the projection into that table's columns.
pub fn select<'a, Value, T>(columns: T) -> SQL<'a, Value>
where
    Value: SQLParam,
    T: ToSQL<'a, Value>,
{
    SQL::from(Token::SELECT).append(columns.into_sql())
}

/// Renders `SELECT DISTINCT <columns>`.
pub fn select_distinct<'a, Value, T>(columns: T) -> SQL<'a, Value>
where
    Value: SQLParam,
    T: ToSQL<'a, Value>,
{
    SQL::from_iter([Token::SELECT, Token::DISTINCT]).append(columns.into_sql())
}

/// Clauses found outside any parentheses of a query used as a set-operation
/// operand.
#[derive(Debug, Default, Clone, Copy)]
struct OperandShape {
    /// `ORDER BY`, `LIMIT`, `OFFSET` or a locking `FOR` clause, which would
    /// otherwise apply to the whole compound (or be rejected before it).
    has_tail: bool,
    /// A `UNION` or `EXCEPT` operator.
    has_union_or_except: bool,
    /// An `INTERSECT` operator.
    has_intersect: bool,
    /// The query opens with a `WITH` clause.
    starts_with_cte: bool,
}

impl OperandShape {
    fn of<V: SQLParam>(sql: &SQL<'_, V>) -> Self {
        let mut shape = Self::default();
        let mut depth = 0usize;
        let mut leading = true;

        for chunk in &sql.chunks {
            match chunk {
                // A sqlcommenter comment may precede the query.
                SQLChunk::Raw(text) if leading && text.trim_start().starts_with("/*") => {
                    continue;
                }
                SQLChunk::Token(Token::LPAREN) => depth += 1,
                SQLChunk::Token(Token::RPAREN) => depth = depth.saturating_sub(1),
                SQLChunk::Token(Token::WITH) if leading => shape.starts_with_cte = true,
                SQLChunk::Token(Token::ORDER | Token::LIMIT | Token::OFFSET | Token::FOR)
                    if depth == 0 =>
                {
                    shape.has_tail = true;
                }
                SQLChunk::Token(Token::UNION | Token::EXCEPT) if depth == 0 => {
                    shape.has_union_or_except = true;
                }
                SQLChunk::Token(Token::INTERSECT) if depth == 0 => shape.has_intersect = true,
                _ => {}
            }
            leading = false;
        }

        shape
    }

    const fn is_compound(self) -> bool {
        self.has_union_or_except || self.has_intersect
    }
}

/// Makes `operand` a single set-operation operand.
///
/// `PostgreSQL` and `MySQL` accept a parenthesized query there. `SQLite` does
/// not, so the operand becomes a derived table instead; its columns keep their
/// names and order.
fn group_set_operand<'a, V: SQLParam>(operand: SQL<'a, V>) -> SQL<'a, V> {
    match V::DIALECT {
        crate::Dialect::SQLite => {
            SQL::from_iter([Token::SELECT, Token::STAR, Token::FROM]).append(operand.parens())
        }
        crate::Dialect::PostgreSQL | crate::Dialect::MySQL => operand.parens(),
    }
}

/// Joins two queries with a set operator, grouping an operand whenever it
/// would not otherwise parse as one operand of this operator:
///
/// - an operand with its own `ORDER BY` / `LIMIT` / `OFFSET`, which would
///   otherwise limit the whole compound or be rejected before the operator;
/// - a compound right operand, so `a.union(b.except(c))` is `A ∪ (B − C)`;
/// - a right operand that opens with `WITH`;
/// - on `PostgreSQL` and `MySQL`, a left `UNION` / `EXCEPT` compound joined by
///   `INTERSECT`, which binds tighter there, so chains apply left to right.
///
/// Plain operands and left-to-right chains render unchanged.
fn set_op<'a, Value, L, R>(left: L, op: Token, all: bool, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    let left = left.into_sql();
    let right = right.into_sql();

    let left_shape = OperandShape::of(&left);
    let intersect_binds_tighter = !matches!(Value::DIALECT, crate::Dialect::SQLite);
    let left = if left_shape.has_tail
        || (intersect_binds_tighter
            && matches!(op, Token::INTERSECT)
            && left_shape.has_union_or_except)
    {
        group_set_operand(left)
    } else {
        left
    };

    let right_shape = OperandShape::of(&right);
    let right = if right_shape.has_tail || right_shape.is_compound() || right_shape.starts_with_cte
    {
        group_set_operand(right)
    } else {
        right
    };

    let op_sql = if all {
        SQL::from(op).push(Token::ALL)
    } else {
        SQL::from(op)
    };

    left.append(op_sql).append(right)
}

/// Renders `<left> UNION <right>`.
///
/// An operand that would not parse as one operand on its own (it has an
/// `ORDER BY` / `LIMIT`, or is itself compound) is grouped first: in
/// parentheses on PostgreSQL and MySQL, as `SELECT * FROM (...)` on SQLite.
///
/// # Examples
///
/// ```
/// use drizzle_core::SQL;
/// use drizzle_core::helpers::union;
/// # use drizzle_core::{Dialect, SQLParam, SQLiteDialect};
/// # use std::borrow::Cow;
/// # #[derive(Debug, Clone, PartialEq)]
/// # struct Value(i64);
/// # impl SQLParam for Value {
/// #     const DIALECT: Dialect = Dialect::SQLite;
/// #     type DialectMarker = SQLiteDialect;
/// # }
/// # impl From<Value> for Cow<'_, Value> {
/// #     fn from(value: Value) -> Self { Cow::Owned(value) }
/// # }
///
/// let sql: SQL<'_, Value> = union(SQL::raw("SELECT 1"), SQL::raw("SELECT 2"));
/// assert_eq!(sql.sql(), "SELECT 1 UNION SELECT 2");
/// ```
pub fn union<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::UNION, false, right)
}

/// Renders `<left> UNION ALL <right>`, grouping operands like [`union`].
pub fn union_all<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::UNION, true, right)
}

/// Renders `<left> INTERSECT <right>`, grouping operands like [`union`].
pub fn intersect<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::INTERSECT, false, right)
}

/// Renders `<left> INTERSECT ALL <right>`, grouping operands like [`union`].
pub fn intersect_all<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::INTERSECT, true, right)
}

/// Renders `<left> EXCEPT <right>`, grouping operands like [`union`].
pub fn except<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::EXCEPT, false, right)
}

/// Renders `<left> EXCEPT ALL <right>`, grouping operands like [`union`].
pub fn except_all<'a, Value, L, R>(left: L, right: R) -> SQL<'a, Value>
where
    Value: SQLParam,
    L: ToSQL<'a, Value>,
    R: ToSQL<'a, Value>,
{
    set_op(left, Token::EXCEPT, true, right)
}

/// Renders `INSERT INTO <table>`.
pub fn insert<'a, Table, Type, Value>(table: &Table) -> SQL<'a, Value>
where
    Type: SQLSchemaType,
    Value: SQLParam,
    Table: SQLTable<'a, Type, Value>,
{
    SQL::from_iter([Token::INSERT, Token::INTO]).append(table)
}

/// Renders the rows of an INSERT, after `INSERT INTO table`.
///
/// Every row lists the columns that any row sets, with the column's default
/// where it sets none itself. Rows that set no column at all, and an empty
/// list of rows, take a form of their own in each dialect.
#[must_use]
pub fn insert_rows<'a, V, Row>(rows: impl IntoIterator<Item = Row>) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    Row: SQLModel<'a, V>,
{
    let rows: Vec<_> = rows.into_iter().collect();
    if rows.is_empty() {
        return insert_no_rows(Row::COLUMNS);
    }
    let mut set = vec![false; Row::COLUMNS.len()];
    for row in &rows {
        row.mark_columns(&mut set);
    }
    let width = set.iter().filter(|set| **set).count();
    if width == 0 {
        return insert_default_rows(rows.len());
    }

    // Per row: its values, the commas between them, two parentheses and the
    // comma after it.
    let chunks = (rows.len() + 1).saturating_mul(2 * width + 2);
    let mut sql = SQL::with_capacity_chunks(chunks);
    sql.push_mut(Token::LPAREN);
    for (index, column) in columns_in(Row::COLUMNS, &set).enumerate() {
        if index > 0 {
            sql.push_mut(Token::COMMA);
        }
        sql.push_mut(SQLChunk::ident_static(column.name));
    }
    sql.push_mut(Token::RPAREN);
    sql.push_mut(Token::VALUES);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            sql.push_mut(Token::COMMA);
        }
        sql.push_mut(Token::LPAREN);
        row.write_values(&set, &mut sql);
        sql.push_mut(Token::RPAREN);
    }
    sql
}

/// Inserts no rows, from a SELECT that returns none, so that the statement
/// still runs: it changes nothing and `RETURNING` returns no rows.
///
/// It names the first primary-key column, which is never a generated column,
/// or else the first column.
fn insert_no_rows<'a, V: SQLParam>(columns: &[crate::ColumnRef]) -> SQL<'a, V> {
    let column = columns
        .iter()
        .find(|column| column.flags.contains(crate::ColumnFlags::PRIMARY_KEY))
        .or_else(|| columns.first());
    let Some(column) = column else {
        return SQL::from(Token::VALUES);
    };
    SQL::ident(column.name)
        .parens()
        .append(SQL::raw(match V::DIALECT {
            crate::Dialect::SQLite => "SELECT NULL WHERE 1 = 0",
            // `OVERRIDING SYSTEM VALUE` allows naming an identity column
            // declared `GENERATED ALWAYS`.
            crate::Dialect::PostgreSQL => "OVERRIDING SYSTEM VALUE SELECT NULL WHERE 1 = 0",
            crate::Dialect::MySQL => "SELECT NULL FROM DUAL WHERE 1 = 0",
        }))
}

/// Inserts `count` rows that leave every column to its default.
fn insert_default_rows<'a, V: SQLParam + 'a>(count: usize) -> SQL<'a, V> {
    let rows = |row: SQL<'a, V>| SQL::join(core::iter::repeat_n(row.parens(), count), Token::COMMA);
    match V::DIALECT {
        crate::Dialect::SQLite | crate::Dialect::PostgreSQL if count == 1 => {
            SQL::from_iter([Token::DEFAULT, Token::VALUES])
        }
        // `DEFAULT VALUES` inserts one row, and SQLite has no DEFAULT keyword
        // inside VALUES. A NULL `rowid` takes the next one and leaves every
        // declared column to its default. (A WITHOUT ROWID table rejects this
        // with "no column named rowid".)
        crate::Dialect::SQLite => SQL::raw("rowid")
            .parens()
            .push(Token::VALUES)
            .append(rows(SQL::from(Token::NULL))),
        // A query without columns inserts one default row per result row.
        // This is raw text because a `SELECT` token followed by `FROM` renders
        // the source's columns.
        crate::Dialect::PostgreSQL => SQL::raw("SELECT FROM").append(SQL::func(
            "generate_series",
            SQL::number(1).push(Token::COMMA).append(SQL::number(count)),
        )),
        crate::Dialect::MySQL => SQL::empty()
            .parens()
            .push(Token::VALUES)
            .append(rows(SQL::empty())),
    }
}

/// Returns the statement `statement` after the WITH clause `with`, which is
/// empty when the query has none.
#[doc(hidden)]
#[must_use]
pub fn start_statement<'a, V: SQLParam>(with: &SQL<'a, V>, statement: SQL<'a, V>) -> SQL<'a, V> {
    if with.chunks.is_empty() {
        statement
    } else {
        with.clone().append(statement)
    }
}

/// Adds the definition `cte` to the WITH clause `with`, which is empty when
/// the query has none.
#[doc(hidden)]
#[must_use]
pub fn with<'a, V: SQLParam>(with: &SQL<'a, V>, cte: SQL<'a, V>) -> SQL<'a, V> {
    let separator = if with.chunks.is_empty() {
        Token::WITH
    } else {
        Token::COMMA
    };
    with.clone().push(separator).append(cte)
}

/// Renders `FROM <source>`.
pub fn from<'a, T, Value>(query: T) -> SQL<'a, Value>
where
    T: ToSQL<'a, Value>,
    Value: SQLParam,
{
    SQL::from(Token::FROM).append(query.into_sql())
}

/// Renders a boolean condition.
///
/// A `None` condition renders `TRUE`, as a condition list whose elements are
/// all `None` does.
pub fn condition<'a, V, E>(condition: E) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    E: Expr<'a, V>,
    E::SQLType: BooleanLike,
{
    condition
        .into_condition_sql()
        .unwrap_or_else(|| SQL::raw(crate::expr::EMPTY_CONJUNCTION))
}

/// Renders `WHERE <condition>`. The condition must be boolean.
///
/// A `None` condition renders `WHERE TRUE`, as a condition list whose
/// elements are all `None` does.
pub fn r#where<'a, V, E>(condition: E) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    E: Expr<'a, V>,
    E::SQLType: BooleanLike,
{
    SQL::from(Token::WHERE).append(self::condition(condition))
}

/// Renders `GROUP BY <expr>, <expr>, ...`.
pub fn group_by<'a, V, I, T>(expressions: I) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    I: IntoIterator<Item = T>,
    T: ToSQL<'a, V>,
{
    SQL::from_iter([Token::GROUP, Token::BY]).append(SQL::join(
        expressions.into_iter().map(ToSQL::into_sql),
        Token::COMMA,
    ))
}

/// Renders `GROUP BY <expr>` from a single item.
///
/// Unlike [`group_by`], this takes one value, which may be a column or a
/// tuple of columns that already renders as a comma-separated list.
pub fn group_by_expr<'a, V, T>(expr: T) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    T: ToSQL<'a, V>,
{
    SQL::from_iter([Token::GROUP, Token::BY]).append(expr.into_sql())
}

/// Renders `HAVING <condition>`. The condition must be boolean.
///
/// A `None` condition renders `HAVING TRUE`, as `r#where` does.
pub fn having<'a, V, E>(condition: E) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    E: Expr<'a, V>,
    E::SQLType: BooleanLike,
{
    SQL::from(Token::HAVING).append(self::condition(condition))
}

/// Renders `ORDER BY <expressions>`.
pub fn order_by<'a, T, V>(expressions: T) -> SQL<'a, V>
where
    T: ToSQL<'a, V>,
    V: SQLParam + 'a,
{
    SQL::from_iter([Token::ORDER, Token::BY]).append(expressions.into_sql())
}

/// Renders `LIMIT <value>` (see [`PaginationArg`]).
#[must_use]
pub fn limit<'a, V, P>(value: P) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    P: PaginationArg<'a, V>,
{
    SQL::from(Token::LIMIT).append(value.into_pagination_sql())
}

/// Renders `OFFSET <value>` (see [`PaginationArg`]) for a query in builder
/// state `State`.
///
/// SQLite and MySQL only take OFFSET as part of a LIMIT clause. When the query
/// has none, they get one that no result reaches.
#[must_use]
pub fn offset<'a, V, State, P>(value: P) -> SQL<'a, V>
where
    V: SQLParam + 'a,
    State: OffsetAllowed,
    P: PaginationArg<'a, V>,
{
    let unlimited = match V::DIALECT {
        _ if State::AFTER_LIMIT => None,
        crate::Dialect::PostgreSQL => None,
        // A negative limit means no limit.
        crate::Dialect::SQLite => Some("-1"),
        crate::Dialect::MySQL => Some(MYSQL_UNBOUNDED_LIMIT),
    };
    let mut sql = SQL::empty();
    if let Some(unlimited) = unlimited {
        sql.push_mut(Token::LIMIT);
        sql.push_mut(SQLChunk::raw_static(unlimited));
    }
    sql.push(Token::OFFSET).append(value.into_pagination_sql())
}

/// Renders `RETURNING <columns>`, or `RETURNING *` for an empty list.
#[must_use]
pub fn returning<'a, V, T>(columns: T) -> SQL<'a, V>
where
    V: SQLParam,
    T: ToSQL<'a, V>,
{
    let columns = columns.into_sql();
    if columns.chunks.is_empty() {
        SQL::from_iter([Token::RETURNING, Token::STAR])
    } else {
        SQL::from(Token::RETURNING).append(columns)
    }
}

/// Renders `UPDATE <table>`.
pub fn update<'a, Table, Type, Value>(table: &Table) -> SQL<'a, Value>
where
    Table: SQLTable<'a, Type, Value>,
    Type: SQLSchemaType,
    Value: SQLParam + 'a,
{
    SQL::from(Token::UPDATE).append(table)
}

/// Renders `SET <assignments>` from a table's update model.
pub fn set<'a, Table, Type, Value>(assignments: &Table::Update) -> SQL<'a, Value>
where
    Value: SQLParam + 'a,
    Table: SQLTable<'a, Type, Value>,
    Type: SQLSchemaType,
{
    SQL::from(Token::SET).append(assignments.to_sql())
}

/// Renders `DELETE FROM <table>`.
pub fn delete<'a, Table, Type, Value>(table: &Table) -> SQL<'a, Value>
where
    Table: SQLTable<'a, Type, Value>,
    Type: SQLSchemaType,
    Value: SQLParam + 'a,
{
    SQL::from_iter([Token::DELETE, Token::FROM]).append(table)
}
