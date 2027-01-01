mod chunk;
mod comment;
mod positions;
mod tokens;

use crate::prelude::*;
use crate::{
    dialect::ParamStyle,
    param::{Param, ParamBind},
    placeholder::Placeholder,
    traits::{BorrowedParam, SQLParam, ToSQL},
};
pub use chunk::*;
pub use comment::{comment, comment_tags};
use core::fmt::Display;
use smallvec::SmallVec;
pub use tokens::*;

#[cfg(feature = "profiling")]
use crate::profile_sql;

/// How many chunks an [`SQL`] holds without an allocation. Builders pass
/// fragments by value, so a larger number makes every step copy more.
const INLINE_CHUNKS: usize = 3;

/// The room a fragment gets when it outgrows its inline storage: enough for
/// the statement or condition it most likely grows into.
const FIRST_ALLOCATION: usize = 16;

/// A SQL fragment: tokens, identifiers, raw text, and bound parameters.
///
/// Every query builder and expression renders to a `SQL`. `V` is the
/// driver's value type (`SQLiteValue`, `PostgresValue`, ...), which also
/// fixes the dialect used to render placeholders: `?` for SQLite and MySQL,
/// `$1, $2, ...` for PostgreSQL.
///
/// Chunks are stored inline for short fragments (up to 3) without a heap
/// allocation.
///
/// # Examples
///
/// ```
/// use drizzle_core::{SQL, Token};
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
/// let sql: SQL<'_, Value> = SQL::raw("SELECT")
///     .append(SQL::ident("name"))
///     .push(Token::FROM)
///     .append(SQL::ident("users"))
///     .push(Token::WHERE)
///     .append(SQL::ident("id"))
///     .push(Token::EQ)
///     .append(SQL::param(Value(7)));
///
/// assert_eq!(sql.sql(), r#"SELECT "name" FROM "users" WHERE "id" = ?"#);
/// assert_eq!(sql.params().collect::<Vec<_>>(), [&Value(7)]);
/// ```
#[derive(Debug, Clone)]
pub struct SQL<'a, V: SQLParam> {
    /// The fragment's chunks, in order.
    pub chunks: SmallVec<[SQLChunk<'a, V>; INLINE_CHUNKS]>,
}

impl<'a, V: SQLParam> SQL<'a, V> {
    const POSITIONAL_PLACEHOLDER: Placeholder = Placeholder::anonymous();

    // ==================== constructors ====================

    /// Creates an empty fragment.
    #[inline]
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            chunks: SmallVec::new_const(),
        }
    }

    /// Creates a fragment holding one keyword or punctuation [`Token`].
    #[inline]
    #[must_use]
    pub fn token(t: Token) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Token(t)],
        }
    }

    /// Creates an empty fragment with room for `capacity` chunks.
    #[inline]
    #[must_use]
    pub fn with_capacity_chunks(capacity: usize) -> Self {
        Self {
            chunks: SmallVec::with_capacity(capacity),
        }
    }

    /// Creates a quoted identifier, such as a table or column name.
    ///
    /// The quote character follows the dialect: `"name"` for SQLite and
    /// PostgreSQL, `` `name` `` for MySQL.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::SQL;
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
    /// assert_eq!(SQL::<Value>::ident("user name").sql(), r#""user name""#);
    /// ```
    #[inline]
    pub fn ident(name: impl Into<Cow<'a, str>>) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Ident(name.into())],
        }
    }

    /// Creates a comma-separated list of quoted column names, without table
    /// qualifiers: `"id", "name"`.
    #[must_use]
    pub fn columns(columns: &[ColumnRef]) -> Self {
        let mut sql = Self::with_capacity_chunks(columns.len().saturating_mul(2));
        for (index, column) in columns.iter().enumerate() {
            if index > 0 {
                sql.push_mut(Token::COMMA);
            }
            sql.push_mut(SQLChunk::ident_static(column.name));
        }
        sql
    }

    /// Creates a fragment of raw SQL text, written as-is.
    ///
    /// The text is not quoted or escaped. Never pass user input here; bind it
    /// with [`SQL::param`] instead.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::SQL;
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
    /// assert_eq!(SQL::<Value>::raw("CURRENT_TIMESTAMP").sql(), "CURRENT_TIMESTAMP");
    /// ```
    #[inline]
    pub fn raw(text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Raw(text.into())],
        }
    }

    /// Creates an unsigned integer literal, written into the SQL text rather
    /// than bound.
    #[inline]
    #[must_use]
    pub fn number(value: usize) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Number(value)],
        }
    }

    /// Creates a bound parameter holding `value`.
    ///
    /// The SQL text gets a placeholder (`?` or `$n`); the value travels
    /// separately and is returned by [`SQL::params`].
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::SQL;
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
    /// let sql = SQL::param(Value(1)).append(SQL::raw("+")).append(SQL::param(Value(2)));
    /// assert_eq!(sql.sql(), "? + ?");
    /// assert_eq!(sql.params().count(), 2);
    /// ```
    #[inline]
    pub fn param(value: impl Into<Cow<'a, V>>) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Param(Param {
                value: Some(value.into()),
                placeholder: Self::POSITIONAL_PLACEHOLDER,
            })],
        }
    }

    /// Creates a bound binary parameter (BLOB / `bytea`).
    ///
    /// Prefer this over `SQL::param(Vec<u8>)`, which some value types treat
    /// as a list rather than one binary value.
    #[inline]
    pub fn bytes(bytes: impl Into<Cow<'a, [u8]>>) -> Self
    where
        V: From<&'a [u8]> + From<Vec<u8>> + Into<Cow<'a, V>>,
    {
        match bytes.into() {
            Cow::Borrowed(value) => Self::param(V::from(value)),
            Cow::Owned(value) => Self::param(V::from(value)),
        }
    }

    /// Creates a reference to a table, rendered as its quoted name.
    ///
    /// Right after `SELECT ... FROM`, a table reference also lets the
    /// renderer expand an empty projection into the table's columns.
    #[inline]
    #[must_use]
    pub fn table(table: &'static TableRef) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Table(table)],
        }
    }

    /// Creates a reference to a column, rendered as `"table"."column"`.
    #[inline]
    #[must_use]
    pub fn column(column: &'static ColumnRef) -> Self {
        Self {
            chunks: smallvec::smallvec![SQLChunk::Column(column)],
        }
    }

    /// Creates a function call: `NAME(args)`.
    ///
    /// A subquery argument gets its own parentheses: `NAME((SELECT ...))`.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::SQL;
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
    /// let sql = SQL::<Value>::func("LOWER", SQL::ident("email"));
    /// assert_eq!(sql.sql(), r#"LOWER("email")"#);
    /// ```
    #[inline]
    pub fn func(name: &'static str, args: Self) -> Self {
        let args = args.parens_if_subquery();
        let mut sql = SQL::raw(name);
        sql.push_mut(Token::LPAREN);
        sql.append_mut(args);
        sql.push_mut(Token::RPAREN);
        sql
    }

    // ==================== builder methods ====================

    /// Appends another fragment and returns the result.
    #[inline]
    #[must_use]
    pub fn append(mut self, other: impl Into<Self>) -> Self {
        self.append_mut(other);
        self
    }

    /// Appends another fragment in place.
    #[inline]
    pub fn append_mut(&mut self, other: impl Into<Self>) {
        #[cfg(feature = "profiling")]
        profile_sql!("append");
        self.take_chunks(&mut other.into());
    }

    /// Moves the chunks of `other` to the end of this fragment.
    fn take_chunks(&mut self, other: &mut Self) {
        if self.chunks.is_empty() && self.chunks.capacity() <= other.chunks.capacity() {
            core::mem::swap(self, other);
            return;
        }
        self.make_room(other.chunks.len());
        // Most fragments are a column or a value, which need no loop.
        if other.chunks.len() == 1 {
            self.chunks.extend(other.chunks.pop());
        } else {
            self.chunks.extend(other.chunks.drain(..));
        }
    }

    /// Appends one item of a list, in parentheses when it is a subquery.
    pub(crate) fn append_item(&mut self, item: impl ToSQL<'a, V>) {
        let start = self.chunks.len();
        item.append_to(self);
        if is_subquery(&self.chunks[start..]) {
            self.chunks.insert(start, SQLChunk::Token(Token::LPAREN));
            self.push_mut(Token::RPAREN);
        }
    }

    #[inline]
    pub(crate) fn make_room(&mut self, additional: usize) {
        if self.chunks.capacity() - self.chunks.len() < additional {
            self.grow(additional);
        }
    }

    #[cold]
    fn grow(&mut self, additional: usize) {
        let len = self.chunks.len() + additional;
        let room = if self.chunks.spilled() {
            len.next_power_of_two()
        } else {
            len.max(FIRST_ALLOCATION)
        };
        self.chunks.grow(room);
    }

    /// Appends one chunk (a [`Token`], parameter, ...) and returns the result.
    #[inline]
    #[must_use]
    pub fn push(mut self, chunk: impl Into<SQLChunk<'a, V>>) -> Self {
        self.push_mut(chunk);
        self
    }

    /// Appends one chunk in place.
    #[inline]
    pub fn push_mut(&mut self, chunk: impl Into<SQLChunk<'a, V>>) {
        self.make_room(1);
        self.chunks.push(chunk.into());
    }

    /// Appends the default of the column at `index` in `table`, for a row
    /// that gives it no value.
    ///
    /// SQLite has no `DEFAULT` keyword inside `VALUES`, so there it is the
    /// default the column declares, or `NULL`. A rowid column takes `NULL`
    /// whatever it declares, which gives it the next id.
    #[doc(hidden)]
    pub fn push_default(&mut self, table: &TableRef, index: usize) {
        let column = &table.columns[index];
        match column.dialect {
            ColumnDialect::SQLite { .. } if table.is_rowid(column) => self.push_mut(Token::NULL),
            ColumnDialect::SQLite {
                default: Some(default),
                ..
            } => {
                self.push_mut(Token::LPAREN);
                self.push_mut(SQLChunk::raw_static(default));
                self.push_mut(Token::RPAREN);
            }
            ColumnDialect::SQLite { default: None, .. } => self.push_mut(Token::NULL),
            ColumnDialect::PostgreSQL { .. } | ColumnDialect::MySQL { .. } => {
                self.push_mut(Token::DEFAULT);
            }
        }
    }

    /// Reserves room for `additional` more chunks.
    #[inline]
    #[must_use]
    pub fn with_capacity(mut self, additional: usize) -> Self {
        self.chunks.reserve(additional);
        self
    }

    // ==================== combinators ====================

    /// Joins fragments with a separator token. Returns an empty fragment for
    /// an empty iterator.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::{SQL, Token};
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
    /// let cols = [SQL::<Value>::ident("id"), SQL::ident("name")];
    /// assert_eq!(SQL::join(cols, Token::COMMA).sql(), r#""id", "name""#);
    /// ```
    pub fn join<T>(sqls: T, separator: Token) -> Self
    where
        T: IntoIterator,
        T::Item: ToSQL<'a, V>,
    {
        #[cfg(feature = "profiling")]
        profile_sql!("join");

        let mut iter = sqls.into_iter();
        let Some(first) = iter.next() else {
            return SQL::empty();
        };

        let mut result = first.into_sql();
        let (lower, upper) = iter.size_hint();
        if let Some(upper) = upper {
            result.chunks.reserve(upper.saturating_mul(2));
        } else if lower > 0 {
            result.chunks.reserve(lower * 2);
        }

        for item in iter {
            result.chunks.push(SQLChunk::Token(separator));
            let other = item.into_sql();
            if !other.chunks.is_empty() {
                result.chunks.extend(other.chunks);
            }
        }
        result
    }

    /// Wraps the fragment in parentheses: `(self)`.
    #[inline]
    #[must_use]
    pub fn parens(mut self) -> Self {
        self.wrap_in_parens();
        self
    }

    /// Wraps the fragment in parentheses in place, which moves its chunks one
    /// further instead of all of them into another fragment.
    #[cold]
    pub(crate) fn wrap_in_parens(&mut self) {
        self.make_room(2);
        self.chunks.insert(0, SQLChunk::Token(Token::LPAREN));
        self.push_mut(Token::RPAREN);
    }

    /// Wraps the fragment in parentheses only when it is a subquery (see
    /// [`SQL::is_subquery`]).
    #[inline(always)]
    #[must_use]
    pub fn parens_if_subquery(mut self) -> Self {
        if self.is_subquery() {
            self.wrap_in_parens();
        }
        self
    }

    /// Whether this is one value or name, which never needs parentheses.
    #[inline]
    pub(crate) fn is_term(&self) -> bool {
        matches!(
            self.chunks.as_slice(),
            [SQLChunk::Column(_) | SQLChunk::Param(_) | SQLChunk::Ident(_) | SQLChunk::Number(_)]
        )
    }

    /// Returns `true` if the fragment starts with a `SELECT` or `WITH` token,
    /// after any comments.
    #[inline]
    pub fn is_subquery(&self) -> bool {
        is_subquery(&self.chunks)
    }

    /// Appends an alias: `self AS "name"`.
    #[inline]
    #[must_use]
    pub fn alias(self, name: impl Into<Cow<'a, str>>) -> Self {
        self.push(Token::AS).push(SQLChunk::Ident(name.into()))
    }

    /// Leaves out the names that a select list gives its expressions, which no
    /// other clause can: `"id" AS "key"` becomes `"id"`.
    #[inline(always)]
    pub(crate) fn without_aliases(mut self) -> Self {
        self.drop_aliases();
        self
    }

    fn drop_aliases(&mut self) {
        let mut depth = 0_i32;
        let mut index = 0;
        while index < self.chunks.len() {
            match &self.chunks[index..] {
                [SQLChunk::Token(Token::LPAREN), ..] => depth += 1,
                [SQLChunk::Token(Token::RPAREN), ..] => depth -= 1,
                [SQLChunk::Token(Token::AS), SQLChunk::Ident(_), ..] if depth == 0 => {
                    self.chunks.drain(index..index + 2);
                    continue;
                }
                _ => {}
            }
            index += 1;
        }
    }

    // ==================== output methods ====================

    /// Copies everything the fragment borrows, giving a fragment valid for
    /// any lifetime.
    ///
    /// Keep the result as `SQL<'static, _>`, or use it in a query that
    /// borrows other data: `'b` is whatever the caller needs. Text and values
    /// the fragment already owns are moved. Placeholders, tables and columns
    /// are kept as they are.
    #[must_use]
    pub fn into_owned<'b>(self) -> SQL<'b, V::At<'b>>
    where
        V: BorrowedParam,
    {
        SQL {
            chunks: self.chunks.into_iter().map(SQLChunk::into_owned).collect(),
        }
    }

    /// Renders the SQL text.
    ///
    /// Placeholders follow the dialect of `V`: `$1, $2, ...` for PostgreSQL,
    /// `:name` (named) or `?` for SQLite, and `?` for MySQL. Use
    /// [`SQL::build`] to get the parameters in the same pass.
    ///
    /// An empty projection, and a table that is all a `SELECT` or `RETURNING`
    /// lists, are written as the columns, in their declared order.
    pub fn sql(&self) -> String {
        #[cfg(feature = "profiling")]
        profile_sql!("sql");
        #[cfg(feature = "profiling")]
        crate::drizzle_profile_scope!("sql_render", "sql.estimate");
        let (sql_cap, _) = self.render_capacity_estimate();
        let mut buf = String::with_capacity(sql_cap);
        self.write_to(&mut buf);
        buf
    }

    /// Whether this statement has a `RETURNING` clause (outside any
    /// parentheses), so it returns rows although it changes data.
    #[must_use]
    pub fn has_returning(&self) -> bool {
        let mut depth = 0usize;
        for chunk in &self.chunks {
            match chunk {
                SQLChunk::Token(Token::LPAREN) => depth += 1,
                SQLChunk::Token(Token::RPAREN) => depth = depth.saturating_sub(1),
                SQLChunk::Token(Token::RETURNING) if depth == 0 => return true,
                _ => {}
            }
        }
        false
    }

    /// Renders the SQL text with every bound value written as a literal
    /// instead of a placeholder.
    ///
    /// For statements that cannot take parameters, such as the body of a
    /// `CREATE VIEW`. Returns `None` when a placeholder has no bound value,
    /// or a value has no literal form in this dialect (see
    /// [`SQLParam::write_literal`]).
    #[must_use]
    pub fn inline_sql(&self) -> Option<String> {
        let mut buf = String::with_capacity(self.render_capacity_estimate().0);
        let complete = self.render(&mut buf, |buf, param| {
            param
                .value
                .as_ref()
                .is_some_and(|value| value.as_ref().write_literal(buf))
        });
        complete.then_some(buf)
    }

    /// Renders the SQL text and collects the bound values in one pass.
    ///
    /// Run the text with the parameters, in order. A libsql server, Cloudflare
    /// D1 and Durable Objects refuse `:name`: render for them with
    /// [`build_with`](Self::build_with) and [`ParamStyle::Question`].
    ///
    /// Placeholders without a bound value are rendered but not collected. For SQLite, a named placeholder
    /// that appears more than once is collected once, since SQLite gives each
    /// distinct `:name` a single slot.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::SQL;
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
    /// let sql = SQL::raw("SELECT").append(SQL::param(Value(1)));
    /// let (text, params) = sql.build();
    /// assert_eq!(text, "SELECT ?");
    /// assert_eq!(params.as_slice(), [&Value(1)]);
    /// ```
    pub fn build(&self) -> (String, SmallVec<[&V; 8]>) {
        self.build_with(ParamStyle::for_dialect(V::DIALECT))
    }

    /// Like [`build`](Self::build), but with a caller-chosen placeholder
    /// style.
    ///
    /// For drivers that speak the dialect but bind parameters differently,
    /// such as the AWS Data API on PostgreSQL, which needs `:1, :2, ...`
    /// instead of `$1, $2, ...`, and Cloudflare D1 on SQLite, which has no
    /// named parameters.
    pub fn build_with(&self, style: ParamStyle) -> (String, SmallVec<[&V; 8]>) {
        #[cfg(feature = "profiling")]
        crate::drizzle_profile_scope!("sql_render", "build");
        let (sql_cap, param_cap) = self.render_capacity_estimate();
        let mut buf = String::with_capacity(sql_cap);
        let mut params: SmallVec<[&V; 8]> = SmallVec::with_capacity(param_cap);
        let mut slots = ParamSlots::default();

        self.render(&mut buf, |buf, param| {
            let slot = slots.next(param);
            slot.write(style, buf);
            if slot.is_new()
                && let Some(value) = &param.value
            {
                params.push(value.as_ref());
            }
            true
        });

        (buf, params)
    }

    /// Writes the SQL text to `buf`, like [`SQL::sql`] without allocating a
    /// new string.
    #[inline]
    pub fn write_to(&self, buf: &mut impl core::fmt::Write) {
        self.write_to_with(buf, ParamStyle::for_dialect(V::DIALECT));
    }

    /// Like [`write_to`](Self::write_to), but with a caller-chosen
    /// placeholder style.
    pub fn write_to_with(&self, buf: &mut impl core::fmt::Write, style: ParamStyle) {
        #[cfg(feature = "profiling")]
        crate::drizzle_profile_scope!("sql_render", "write_to");
        let mut slots = ParamSlots::default();
        self.render(buf, |buf, param| {
            slots.next(param).write(style, buf);
            true
        });
    }

    /// Writes the SQL text to `buf`, with `write_param` writing each
    /// parameter. Every rendering of a statement goes through here.
    ///
    /// Stops and returns `false` when `write_param` does.
    pub(crate) fn render<'s, W: core::fmt::Write>(
        &'s self,
        buf: &mut W,
        mut write_param: impl FnMut(&mut W, &'s Param<'a, V>) -> bool,
    ) -> bool {
        let mut index = 0;
        let mut previous = Spacing::START;
        while let Some(chunk) = self.chunks.get(index) {
            let spacing = chunk.spacing();
            let is_spaced = previous.needs_space_before(spacing);
            previous = spacing;
            if let SQLChunk::Token(token) = chunk {
                if matches!(token, Token::FROM)
                    && let Some(head) = index.checked_sub(1)
                    && self.ends_select_head(head)
                {
                    self.write_select_columns(buf, head);
                }
                let _ = buf.write_str(if is_spaced {
                    token.as_spaced_str()
                } else {
                    token.as_str()
                });
                index += 1;
                continue;
            }
            if is_spaced {
                let _ = buf.write_char(' ');
            }
            match chunk {
                SQLChunk::Param(param) => {
                    if !write_param(buf, param) {
                        return false;
                    }
                }
                // A table written as its columns also takes the `AS alias`
                // after it, whose spacing is that of the table.
                SQLChunk::Table(table) => index = self.write_table(buf, index, table),
                _ => chunk.write(buf),
            }
            index += 1;
        }
        true
    }

    /// Writes the table at `index` and returns the index of the last chunk it
    /// wrote.
    ///
    /// Where the table is all that a `SELECT` or `RETURNING` lists, alone or
    /// as `table AS alias`, that is its columns: rows are read by position in
    /// the declared order, which `*` does not give once the database has the
    /// columns in another one. Anywhere else it is the table's name.
    fn write_table(
        &self,
        buf: &mut impl core::fmt::Write,
        index: usize,
        table: &TableRef,
    ) -> usize {
        // Most tables follow FROM or JOIN, which starts no list.
        let head = match self.chunks[..index].last() {
            Some(SQLChunk::Token(
                head @ (Token::SELECT | Token::DISTINCT | Token::RPAREN | Token::RETURNING),
            )) => head,
            _ => {
                chunk::write_table_name(V::DIALECT, buf, table);
                return index;
            }
        };
        let alias = self.alias_after(index);
        let last = if alias.is_some() { index + 2 } else { index };
        let is_list = matches!(head, Token::RETURNING)
            || matches!(
                self.chunks.get(last + 1),
                None | Some(SQLChunk::Token(Token::FROM))
            ) && self.ends_select_head(index - 1);
        if !is_list {
            chunk::write_table_name(V::DIALECT, buf, table);
            return index;
        }
        // SQLite takes no `table.*` in RETURNING.
        if table.column_names.is_empty()
            && matches!(head, Token::RETURNING)
            && V::DIALECT == crate::Dialect::SQLite
        {
            let _ = buf.write_char('*');
        } else {
            Self::write_qualified_columns_as(buf, table, alias);
        }
        last
    }

    /// The alias of the table at `index`, when `AS "alias"` follows it.
    fn alias_after(&self, index: usize) -> Option<&str> {
        match self.chunks.get(index + 1..index + 3) {
            Some([SQLChunk::Token(Token::AS), SQLChunk::Ident(alias)]) => Some(alias.as_ref()),
            _ => None,
        }
    }

    /// Whether the chunk at `index` ends a `SELECT` head, so that the
    /// projection comes next: `SELECT`, `SELECT DISTINCT`, or PostgreSQL's
    /// `SELECT DISTINCT ON (...)`.
    fn ends_select_head(&self, index: usize) -> bool {
        let token_at = |position: Option<usize>| match position.and_then(|p| self.chunks.get(p)) {
            Some(SQLChunk::Token(token)) => Some(*token),
            _ => None,
        };

        match self.chunks[index] {
            SQLChunk::Token(Token::SELECT) => true,
            SQLChunk::Token(Token::DISTINCT) => {
                matches!(token_at(index.checked_sub(1)), Some(Token::SELECT))
            }
            SQLChunk::Token(Token::RPAREN) => {
                // Find the `(` this `)` closes, then look for `SELECT DISTINCT ON`.
                let mut depth = 0usize;
                let mut open = None;
                for position in (0..index).rev() {
                    match self.chunks[position] {
                        SQLChunk::Token(Token::RPAREN) => depth += 1,
                        SQLChunk::Token(Token::LPAREN) if depth == 0 => {
                            open = Some(position);
                            break;
                        }
                        SQLChunk::Token(Token::LPAREN) => depth -= 1,
                        _ => {}
                    }
                }
                open.is_some_and(|open| {
                    matches!(token_at(open.checked_sub(1)), Some(Token::ON))
                        && matches!(token_at(open.checked_sub(2)), Some(Token::DISTINCT))
                        && matches!(token_at(open.checked_sub(3)), Some(Token::SELECT))
                })
            }
            _ => false,
        }
    }

    /// Writes the projection of a `SELECT` head that ends at `head_end`, right
    /// in front of a `FROM`: every column of each table, CTE and
    /// derived table in the following `FROM` clause, or `*` when it starts
    /// with anything else.
    #[inline]
    pub(crate) fn write_select_columns(&self, buf: &mut impl core::fmt::Write, head_end: usize) {
        let _ = buf.write_char(' ');
        match self.chunks.get(self.first_source_name(head_end + 2)) {
            Some(SQLChunk::Table(_)) => {
                let mut first = true;
                let mut depth = 0usize;

                for (index, chunk) in self.chunks.iter().enumerate().skip(head_end + 2) {
                    match chunk {
                        SQLChunk::Token(Token::LPAREN) => depth += 1,
                        SQLChunk::Token(Token::RPAREN) if depth == 0 => break,
                        SQLChunk::Token(Token::RPAREN) => depth -= 1,
                        SQLChunk::Token(
                            Token::WHERE
                            | Token::GROUP
                            | Token::HAVING
                            | Token::ORDER
                            | Token::LIMIT
                            | Token::OFFSET
                            | Token::WINDOW
                            | Token::FOR
                            | Token::UNION
                            | Token::INTERSECT
                            | Token::EXCEPT
                            | Token::SELECT,
                        ) if depth == 0 => break,
                        SQLChunk::Table(table) if depth == 0 => {
                            if !first {
                                let _ = buf.write_str(", ");
                            }
                            Self::write_qualified_columns_as(buf, table, self.alias_after(index));
                            first = false;
                        }
                        _ => {}
                    }
                }
            }
            _ => {
                let _ = buf.write_str(Token::STAR.as_str());
            }
        }
    }

    /// The index of the chunk that names the first source of a `FROM` clause:
    /// `start`, or what follows `(...) AS` when a parenthesis opens there.
    fn first_source_name(&self, start: usize) -> usize {
        let mut depth = 0usize;
        for (index, chunk) in self.chunks.iter().enumerate().skip(start) {
            match chunk {
                SQLChunk::Token(Token::LPAREN) => depth += 1,
                SQLChunk::Token(Token::RPAREN) => depth = depth.saturating_sub(1),
                SQLChunk::Token(Token::AS) if depth == 0 => return index + 1,
                _ if depth == 0 => return index,
                _ => {}
            }
        }
        self.chunks.len()
    }

    #[inline]
    fn write_qualified_columns_as(
        buf: &mut impl core::fmt::Write,
        table: &TableRef,
        alias: Option<&str>,
    ) {
        if alias.is_none()
            && let Some(columns) = table.quoted_columns()
        {
            let _ = buf.write_str(columns);
            return;
        }
        let write_source = |buf: &mut _| match alias {
            Some(alias) => chunk::write_dialect_quoted_ident(V::DIALECT, buf, alias),
            None => chunk::write_table_name(V::DIALECT, buf, table),
        };
        if table.column_names.is_empty() {
            write_source(buf);
            let _ = buf.write_str(".*");
        }
        for (index, column) in table.column_names.iter().enumerate() {
            if index > 0 {
                let _ = buf.write_str(", ");
            }
            write_source(buf);
            let _ = buf.write_char('.');
            chunk::write_dialect_quoted_ident(V::DIALECT, buf, column);
        }
    }

    #[inline]
    fn render_capacity_estimate(&self) -> (usize, usize) {
        let mut sql_cap = 0;
        let mut param_cap = 0;
        for chunk in &self.chunks {
            // One more for the space.
            sql_cap += 1 + match chunk {
                SQLChunk::Token(token) => token.as_str().len(),
                SQLChunk::Ident(name) => name.len() + 2,
                SQLChunk::Raw(text) => text.len(),
                SQLChunk::Column(column) => column.quoted.map_or(30, |quoted| quoted.text_len()),
                SQLChunk::Table(table) => table.quoted.map_or(30, |quoted| quoted.text_len()),
                SQLChunk::Number(_) => 4,
                SQLChunk::Param(_) => {
                    param_cap += 1;
                    4
                }
            };
        }
        // The 4 bytes are enough up to `$999`.
        let mut more = param_cap / 1000;
        while more > 0 {
            sql_cap += param_cap;
            more /= 10;
        }
        (sql_cap.max(128), param_cap)
    }

    /// Returns the bound values, in order. Placeholders without a value are
    /// skipped.
    #[inline]
    pub fn params(&self) -> impl Iterator<Item = &V> + use<'_, V> {
        self.chunks.iter().filter_map(|chunk| {
            if let SQLChunk::Param(Param {
                value: Some(value), ..
            }) = chunk
            {
                Some(value.as_ref())
            } else {
                None
            }
        })
    }

    /// Fills named placeholders with values, matching by name.
    ///
    /// Placeholders whose name is not in `params` keep no value. Values can
    /// come from [`TypedPlaceholder::bind`](crate::TypedPlaceholder::bind),
    /// which also checks the value's SQL type.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::{ParamBind, Placeholder, SQL, ToSQL, Token};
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
    /// let sql: SQL<'_, Value> = SQL::ident("id")
    ///     .push(Token::EQ)
    ///     .append(Placeholder::named("id").into_sql());
    /// assert_eq!(sql.params().count(), 0);
    ///
    /// let bound = sql.bind([ParamBind::new("id", Value(3))]);
    /// assert_eq!(bound.sql(), r#""id" = :id"#);
    /// assert_eq!(bound.params().collect::<Vec<_>>(), [&Value(3)]);
    /// ```
    #[must_use]
    pub fn bind<T: SQLParam + Into<V>>(
        self,
        params: impl IntoIterator<Item: Into<ParamBind<'a, T>>>,
    ) -> Self {
        #[cfg(feature = "profiling")]
        profile_sql!("bind");

        let binds: SmallVec<[(&str, V); 4]> = params
            .into_iter()
            .map(Into::into)
            .map(|p| (p.name, p.value.into()))
            .collect();

        let mut sql = self;
        for chunk in &mut sql.chunks {
            if let SQLChunk::Param(param) = chunk
                && let Some(name) = param.placeholder.name
                && let Some((_, value)) = binds.iter().find(|(bound, _)| *bound == name)
            {
                param.value = Some(Cow::Owned(value.clone()));
            }
        }
        sql
    }
}

/// Hands out the slots that the values of one statement are bound to.
///
/// Every parameter takes the next slot, except a named one on SQLite that
/// appeared before: it reads the slot of its first occurrence.
#[derive(Default)]
pub(crate) struct ParamSlots {
    taken: usize,
    named: SmallVec<[(&'static str, usize); 4]>,
}

/// The slot of a parameter.
#[derive(Clone, Copy)]
pub(crate) struct ParamSlot {
    /// Its 1-based position.
    index: usize,
    /// The parameter's name, on SQLite. Other dialects have no named
    /// parameters.
    name: Option<&'static str>,
    /// Whether an earlier parameter of the same name reads it too.
    repeated: bool,
}

impl ParamSlots {
    /// The slot of `param`, the next parameter of the statement.
    pub(crate) fn next<V: SQLParam>(&mut self, param: &Param<'_, V>) -> ParamSlot {
        let name = param
            .placeholder
            .name
            .filter(|name| matches!(V::DIALECT, crate::Dialect::SQLite) && !name.is_empty());
        if let Some(new) = name
            && let Some((_, index)) = self.named.iter().find(|(taken, _)| *taken == new)
        {
            return ParamSlot {
                index: *index,
                name,
                repeated: true,
            };
        }
        self.taken += 1;
        if let Some(name) = name {
            self.named.push((name, self.taken));
        }
        ParamSlot {
            index: self.taken,
            name,
            repeated: false,
        }
    }
}

impl ParamSlot {
    /// Whether no earlier parameter reads it, so that it needs a value.
    pub(crate) const fn is_new(self) -> bool {
        !self.repeated
    }

    /// Writes the placeholder that reads this slot.
    pub(crate) fn write(self, style: ParamStyle, buf: &mut impl core::fmt::Write) {
        match (style, self.name) {
            (ParamStyle::Named, Some(name)) if is_parameter_name(name) => {
                let _ = buf.write_char(':');
                let _ = buf.write_str(name);
            }
            // A plain `?` would take the next slot.
            (ParamStyle::Named | ParamStyle::Question, _) if self.repeated => {
                let _ = buf.write_char('?');
                crate::dialect::write_number(buf, self.index);
            }
            _ => style.write(self.index, buf),
        }
    }
}

/// Whether `:name` is one SQL token: `:user-id` would subtract `id` from
/// `:user`.
fn is_parameter_name(name: &str) -> bool {
    name.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !name.starts_with(|first: char| first.is_ascii_digit())
}

/// Whether `chunks` start with a `SELECT` or `WITH` token, after any comments.
#[inline]
fn is_subquery<V: SQLParam>(chunks: &[SQLChunk<'_, V>]) -> bool {
    let first = chunks
        .iter()
        .find(|chunk| !matches!(chunk, SQLChunk::Raw(text) if text.starts_with("/*")));
    matches!(first, Some(SQLChunk::Token(Token::SELECT | Token::WITH)))
}

impl<V: SQLParam> Default for SQL<'_, V> {
    #[inline]
    fn default() -> Self {
        Self::empty()
    }
}

impl<'a, V: SQLParam + 'a> From<&'a str> for SQL<'a, V> {
    #[inline]
    fn from(s: &'a str) -> Self {
        SQL::raw(s)
    }
}

impl<V: SQLParam> From<Token> for SQL<'_, V> {
    #[inline]
    fn from(value: Token) -> Self {
        SQL::token(value)
    }
}

impl<'a, V: SQLParam + 'a> AsRef<Self> for SQL<'a, V> {
    #[inline]
    fn as_ref(&self) -> &Self {
        self
    }
}

impl<V: SQLParam + core::fmt::Display> Display for SQL<'_, V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let params: Vec<_> = self.params().collect();
        write!(f, r#"sql: "{}", params: {:?}"#, self.sql(), params)
    }
}

impl<'a, V: SQLParam + 'a> ToSQL<'a, V> for SQL<'a, V> {
    fn to_sql(&self) -> Self {
        self.clone()
    }

    fn into_sql(self) -> Self {
        self
    }
}

impl<'a, V: SQLParam, T> FromIterator<T> for SQL<'a, V>
where
    SQLChunk<'a, V>: From<T>,
{
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let chunks = iter
            .into_iter()
            .map(SQLChunk::from)
            .collect::<SmallVec<_>>();
        Self { chunks }
    }
}

impl<'a, V: SQLParam> IntoIterator for SQL<'a, V> {
    type Item = SQLChunk<'a, V>;
    type IntoIter = smallvec::IntoIter<[SQLChunk<'a, V>; INLINE_CHUNKS]>;

    fn into_iter(self) -> Self::IntoIter {
        self.chunks.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dialect, MySQLDialect};

    #[derive(Clone, Debug)]
    struct TestParam;

    impl SQLParam for TestParam {
        const DIALECT: Dialect = Dialect::MySQL;
        type DialectMarker = MySQLDialect;
    }

    impl BorrowedParam for TestParam {
        type At<'b> = TestParam;

        fn lend(&self) -> Self {
            self.clone()
        }

        fn detach<'b>(self) -> Self::At<'b> {
            self
        }
    }

    impl From<TestParam> for Cow<'_, TestParam> {
        fn from(value: TestParam) -> Self {
            Cow::Owned(value)
        }
    }

    #[test]
    fn into_owned_preserves_every_chunk_kind() {
        let raw = String::from("COALESCE(");
        let identifier = String::from("display_name");
        let sql = SQL::raw(raw.as_str())
            .append(SQL::ident(identifier.as_str()))
            .push(Token::COMMA)
            .append(SQL::param(TestParam))
            .push(Token::COMMA)
            .push(Param::<TestParam>::from(Placeholder::named("fallback")))
            .push(Token::RPAREN);

        let owned = sql.into_owned();
        drop(raw);
        drop(identifier);

        assert_eq!(owned.sql(), "COALESCE(`display_name`, ?, ?)");
        assert_eq!(owned.params().count(), 1);
        assert_eq!(
            owned
                .chunks
                .iter()
                .filter(|chunk| matches!(chunk, SQLChunk::Param(param) if param.value.is_none()))
                .count(),
            1
        );
    }

    #[test]
    fn columns_renders_an_identifier_list() {
        let columns = [
            ColumnRef::sql("users", "first"),
            ColumnRef::sql("users", "last`name"),
        ];

        assert_eq!(
            SQL::<TestParam>::columns(&columns).sql(),
            "`first`, `last``name`"
        );
    }

    #[test]
    fn select_star_uses_the_table_alias_to_qualify_columns() {
        let table = const { &TableRef::sql("users", &["id", "name"]) };
        let query = SQL::<TestParam>::from(Token::SELECT)
            .push(Token::FROM)
            .append(SQL::table(table).alias("u"));

        assert_eq!(
            query.sql(),
            "SELECT `u`.`id`, `u`.`name` FROM `users` AS `u`"
        );
    }

    #[test]
    fn nested_select_star_keeps_derived_alias_in_outer_projection() {
        let source = SQL::<TestParam>::from(Token::SELECT)
            .push(Token::FROM)
            .append(SQL::table(
                const { &TableRef::sql("posts", &["id", "name"]) },
            ))
            .parens()
            .push(Token::AS)
            .append(SQL::table(const { &TableRef::sql("post_rows", &[]) }));
        let query = SQL::<TestParam>::from(Token::SELECT)
            .push(Token::FROM)
            .append(SQL::table(const { &TableRef::sql("users", &["id"]) }))
            .append(SQL::raw(" INNER JOIN LATERAL "))
            .append(source)
            .push(Token::ON)
            .append(SQL::raw("TRUE"));

        assert_eq!(
            query.sql(),
            "SELECT `users`.`id`, `post_rows`.* FROM `users` INNER JOIN LATERAL (SELECT `posts`.`id`, `posts`.`name` FROM `posts`) AS `post_rows` ON TRUE"
        );
    }
}
