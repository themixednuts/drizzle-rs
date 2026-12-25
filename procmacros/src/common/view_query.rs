//! `query(...)`, the `SELECT` of a view written in the attribute.
//!
//! The clauses become SQL at compile time. Every function in them is also
//! called by its name in `drizzle::core::expr`, which checks the types of the
//! columns.

use drizzle_types::Dialect;
use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::token::{Bracket, Paren};
use syn::{Error, Ident, Lit, LitInt, Path, Result, Token, bracketed, parenthesized};

use super::const_sql::ConstSql;
use super::names::{column_name, table_name};
use super::table::{TableDialect, dialect};

/// The clauses of `query(...)`.
#[derive(Default)]
pub struct ViewQuery {
    select: Vec<Expr>,
    from: Option<Path>,
    joins: Vec<Join>,
    filter: Option<Expr>,
    group_by: Vec<Column>,
    having: Option<Expr>,
    order_by: Vec<OrderBy>,
    limit: Option<u64>,
    offset: Option<u64>,
}

struct Join {
    keyword: &'static str,
    table: Path,
    condition: Option<Expr>,
}

struct OrderBy {
    expr: Expr,
    direction: &'static str,
}

/// `Table::column`.
struct Column(Path);

enum Expr {
    Column(Column),
    Literal(Lit),
    Call {
        function: Ident,
        syntax: Syntax,
        args: Vec<Self>,
    },
}

/// How SQL writes a call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    /// `a = b`
    Infix(&'static str),
    /// `a IS NULL`
    Suffix(&'static str),
    /// `a BETWEEN b AND c`
    Between(&'static str),
    /// `a IN (b, c)`
    In,
    /// `(a AND b AND c)`
    List(&'static str),
    /// `NOT a`
    Not,
    /// `SUM(a)`
    Aggregate(&'static str),
    /// `COUNT(*)`
    CountAll,
}

impl Syntax {
    fn of(function: &Ident) -> Option<Self> {
        Some(match function.to_string().as_str() {
            "eq" => Self::Infix("="),
            "neq" => Self::Infix("<>"),
            "gt" => Self::Infix(">"),
            "gte" => Self::Infix(">="),
            "lt" => Self::Infix("<"),
            "lte" => Self::Infix("<="),
            "like" => Self::Infix("LIKE"),
            "not_like" => Self::Infix("NOT LIKE"),
            "is_null" => Self::Suffix("IS NULL"),
            "is_not_null" => Self::Suffix("IS NOT NULL"),
            "between" => Self::Between("BETWEEN"),
            "not_between" => Self::Between("NOT BETWEEN"),
            "in_array" => Self::In,
            "and" => Self::List(" AND "),
            "or" => Self::List(" OR "),
            "not" => Self::Not,
            "count" => Self::Aggregate("COUNT("),
            "count_distinct" => Self::Aggregate("COUNT(DISTINCT "),
            "sum" => Self::Aggregate("SUM("),
            "avg" => Self::Aggregate("AVG("),
            "min" => Self::Aggregate("MIN("),
            "max" => Self::Aggregate("MAX("),
            _ => return None,
        })
    }

    /// Reads the arguments of `function`.
    fn args(self, function: &Ident, input: ParseStream) -> Result<Vec<Expr>> {
        let count = match self {
            Self::CountAll => 0,
            Self::Suffix(_) | Self::Not | Self::Aggregate(_) => 1,
            Self::Infix(_) => 2,
            Self::Between(_) => 3,
            Self::List(_) if !input.peek(Bracket) => 2,
            Self::In | Self::List(_) => {
                let mut args = Vec::new();
                if self == Self::In {
                    args.push(input.parse()?);
                    input.parse::<Token![,]>()?;
                }
                let content;
                bracketed!(content in input);
                let list: Vec<Expr> = comma_separated(&content)?;
                input.parse::<Option<Token![,]>>()?;
                if list.is_empty() {
                    let message = format!("the list of `{function}` cannot be empty");
                    return Err(Error::new(function.span(), message));
                }
                args.extend(list);
                return Ok(args);
            }
        };
        let args: Vec<Expr> = comma_separated(input)?;
        if args.len() == count {
            return Ok(args);
        }
        let s = if count == 1 { "" } else { "s" };
        let message = format!("`{function}` takes {count} argument{s}");
        Err(Error::new(function.span(), message))
    }
}

impl Parse for ViewQuery {
    fn parse(input: ParseStream) -> Result<Self> {
        let mut query = Self::default();
        let mut seen: Vec<Ident> = Vec::new();
        while !input.is_empty() {
            let clause: Ident = input.parse()?;
            let content;
            parenthesized!(content in input);
            let content = &content;
            let name = clause.to_string();
            if let Some(keyword) = join_keyword(&name) {
                query.joins.push(Join::parse(keyword, &clause, content)?);
            } else {
                match name.as_str() {
                    "select" => query.select = comma_separated(content)?,
                    "from" => query.from = Some(content.parse()?),
                    "filter" => query.filter = Some(content.parse()?),
                    "group_by" => query.group_by = comma_separated(content)?,
                    "having" => query.having = Some(content.parse()?),
                    "order_by" => query.order_by = comma_separated(content)?,
                    "limit" => query.limit = Some(content.parse::<LitInt>()?.base10_parse()?),
                    "offset" => query.offset = Some(content.parse::<LitInt>()?.base10_parse()?),
                    _ => {
                        let message = format!("unknown query clause `{name}`");
                        return Err(Error::new(clause.span(), message));
                    }
                }
                if seen.contains(&clause) {
                    let message = format!("duplicate `{name}` clause");
                    return Err(Error::new(clause.span(), message));
                }
                seen.push(clause);
            }
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        for (clause, is_empty) in [
            ("select", query.select.is_empty()),
            ("from", query.from.is_none()),
        ] {
            if is_empty {
                let message = format!("query requires a `{clause}(...)` clause");
                return Err(Error::new(Span::call_site(), message));
            }
        }
        Ok(query)
    }
}

fn join_keyword(clause: &str) -> Option<&'static str> {
    Some(match clause {
        "join" | "inner_join" => "JOIN",
        "left_join" => "LEFT JOIN",
        "right_join" => "RIGHT JOIN",
        "full_join" => "FULL JOIN",
        "cross_join" => "CROSS JOIN",
        _ => return None,
    })
}

impl Join {
    fn parse(keyword: &'static str, clause: &Ident, input: ParseStream) -> Result<Self> {
        let table = input.parse()?;
        input.parse::<Option<Token![,]>>()?;
        let condition: Option<Expr> = if input.is_empty() {
            None
        } else {
            Some(input.parse()?)
        };
        input.parse::<Option<Token![,]>>()?;
        match (keyword, &condition) {
            ("CROSS JOIN", Some(_)) => {
                Err(Error::new(clause.span(), "`cross_join` takes no condition"))
            }
            ("CROSS JOIN", None) | (_, Some(_)) => Ok(Self {
                keyword,
                table,
                condition,
            }),
            (_, None) => Err(Error::new(
                clause.span(),
                format!("`{clause}` takes a table and a condition"),
            )),
        }
    }
}

impl Parse for OrderBy {
    fn parse(input: ParseStream) -> Result<Self> {
        let direction = match peek_function(input) {
            Some(function) if function == "asc" => " ASC",
            Some(function) if function == "desc" => " DESC",
            _ => {
                return Ok(Self {
                    expr: input.parse()?,
                    direction: "",
                });
            }
        };
        input.parse::<Ident>()?;
        let content;
        parenthesized!(content in input);
        Ok(Self {
            expr: content.parse()?,
            direction,
        })
    }
}

impl Parse for Column {
    fn parse(input: ParseStream) -> Result<Self> {
        let path: Path = input.parse()?;
        if path.segments.len() < 2 {
            let message = "expected a column as `Table::column`";
            return Err(Error::new_spanned(&path, message));
        }
        Ok(Self(path))
    }
}

impl Parse for Expr {
    fn parse(input: ParseStream) -> Result<Self> {
        if input.peek(Lit) || input.peek(Token![-]) {
            let literal: Lit = input.parse()?;
            return match literal {
                Lit::Str(_) | Lit::Int(_) | Lit::Float(_) | Lit::Bool(_) => {
                    Ok(Self::Literal(literal))
                }
                _ => Err(Error::new(
                    literal.span(),
                    "expected a string, a number or a boolean",
                )),
            };
        }
        let Some(function) = peek_function(input) else {
            return Ok(Self::Column(input.parse()?));
        };
        let Some(syntax) = Syntax::of(&function) else {
            let message = match function.to_string().as_str() {
                name @ ("asc" | "desc") => format!("`{name}` belongs in `order_by(...)`"),
                name => format!("unknown function `{name}`"),
            };
            return Err(Error::new(function.span(), message));
        };
        input.parse::<Ident>()?;
        let content;
        parenthesized!(content in input);
        // `count(())` counts rows.
        if function == "count" && content.peek(Paren) {
            let unit;
            parenthesized!(unit in content);
            if unit.is_empty() && content.is_empty() {
                return Ok(Self::Call {
                    function,
                    syntax: Syntax::CountAll,
                    args: Vec::new(),
                });
            }
            return Err(Error::new(
                function.span(),
                "`count` takes a column or `()`",
            ));
        }
        let args = syntax.args(&function, &content)?;
        Ok(Self::Call {
            function,
            syntax,
            args,
        })
    }
}

/// The name of the function that `input` calls next.
fn peek_function(input: ParseStream) -> Option<Ident> {
    (input.peek(Ident) && input.peek2(Paren))
        .then(|| input.fork().parse().ok())
        .flatten()
}

fn comma_separated<T: Parse>(input: ParseStream) -> Result<Vec<T>> {
    Ok(Punctuated::<T, Token![,]>::parse_terminated(input)?
        .into_iter()
        .collect())
}

impl Column {
    /// The table's type: every segment but the column, so a table can be
    /// named by its module's path.
    fn table(&self) -> Path {
        let mut table = self.0.clone();
        table.segments.pop();
        table.segments.pop_punct();
        table
    }

    fn sql<D: TableDialect>(&self) -> ConstSql {
        let mut sql = table_name::<D>(&self.table(), D::QUOTE);
        sql.push(".").push_name(column_name::<D>(&self.0), D::QUOTE);
        sql
    }
}

impl Expr {
    fn sql<D: TableDialect>(&self) -> ConstSql {
        let (syntax, args) = match self {
            Self::Column(column) => return column.sql::<D>(),
            Self::Literal(literal) => return literal_sql(literal, dialect::<D>()).into(),
            Self::Call { syntax, args, .. } => (*syntax, args),
        };
        let mut sql = ConstSql::default();
        match (syntax, args.as_slice()) {
            (Syntax::Infix(operator), [left, right]) => {
                sql.append(left.operand::<D>())
                    .push(&format!(" {operator} "))
                    .append(right.operand::<D>());
            }
            (Syntax::Between(operator), [operand, low, high]) => {
                sql.append(operand.operand::<D>())
                    .push(&format!(" {operator} "))
                    .append(low.operand::<D>())
                    .push(" AND ")
                    .append(high.operand::<D>());
            }
            (Syntax::In, [operand, values @ ..]) => {
                sql.append(operand.operand::<D>())
                    .push(" IN (")
                    .append(join::<D>(values, ", "))
                    .push(")");
            }
            (Syntax::List(operator), conditions) => {
                sql.push("(")
                    .append(join::<D>(conditions, operator))
                    .push(")");
            }
            (Syntax::Suffix(suffix), [operand]) => {
                sql.append(operand.operand::<D>())
                    .push(&format!(" {suffix}"));
            }
            (Syntax::Not, [condition]) => {
                sql.push("NOT ").append(condition.operand::<D>());
            }
            (Syntax::Aggregate(function), [arg]) => {
                sql.push(function).append(arg.sql::<D>()).push(")");
            }
            (Syntax::CountAll, _) => {
                sql.push("COUNT(*)");
            }
            _ => unreachable!("`Syntax::args` counts the arguments"),
        }
        sql
    }

    /// The SQL as part of another expression, in parentheses if an operator
    /// next to it could bind more tightly than its own.
    fn operand<D: TableDialect>(&self) -> ConstSql {
        let sql = self.sql::<D>();
        let is_closed = !matches!(
            self,
            Self::Call {
                syntax: Syntax::Infix(_)
                    | Syntax::Suffix(_)
                    | Syntax::Between(_)
                    | Syntax::In
                    | Syntax::Not,
                ..
            }
        );
        if is_closed {
            return sql;
        }
        let mut closed = ConstSql::from("(");
        closed.append(sql).push(")");
        closed
    }

    /// Calls the functions, so that the compiler checks the arguments.
    fn check<D: TableDialect>(&self) -> TokenStream {
        let (function, syntax, args) = match self {
            Self::Column(Column(path)) => return path.to_token_stream(),
            Self::Literal(literal) => return literal.to_token_stream(),
            Self::Call {
                function,
                syntax,
                args,
            } => (function, *syntax, args.iter().map(Self::check::<D>)),
        };
        let function = quote!(drizzle::core::expr::#function);
        let mut args = args;
        match syntax {
            Syntax::CountAll => {
                let value = D::value_type();
                quote!(#function::<#value, _>(()))
            }
            Syntax::In => {
                let operand = args.next();
                quote!(#function(#operand, [#(#args),*]))
            }
            Syntax::List(_) => {
                let first = args.next().unwrap_or_default();
                args.fold(first, |left, right| quote!(#function(#left, #right)))
            }
            _ => quote!(#function(#(#args),*)),
        }
    }
}

fn join<D: TableDialect>(exprs: &[Expr], separator: &str) -> ConstSql {
    ConstSql::join(exprs.iter().map(Expr::sql::<D>), separator)
}

fn literal_sql(literal: &Lit, dialect: Dialect) -> String {
    match literal {
        // The digits, without a suffix such as `i64`.
        Lit::Int(value) => value.base10_digits().to_owned(),
        Lit::Float(value) => value.base10_digits().to_owned(),
        Lit::Str(value) => {
            let mut value = value.value().replace('\'', "''");
            if dialect == Dialect::MySQL {
                value = value.replace('\\', "\\\\");
            }
            format!("'{value}'")
        }
        Lit::Bool(value) => match (dialect, value.value) {
            (Dialect::SQLite, value) => u8::from(value).to_string(),
            (_, true) => "TRUE".to_owned(),
            (_, false) => "FALSE".to_owned(),
        },
        _ => unreachable!("`Expr` has no other literals"),
    }
}

impl ViewQuery {
    /// The `SELECT`, whose items have the names of the view's `columns`.
    pub fn sql<D: TableDialect>(&self, columns: &[String]) -> Result<ConstSql> {
        let error = |message: String| Err(Error::new(Span::call_site(), message));
        if self.select.len() != columns.len() {
            return error(format!(
                "query has {} SELECT items but struct has {} fields",
                self.select.len(),
                columns.len()
            ));
        }
        let dialect = dialect::<D>();
        if dialect == Dialect::MySQL && self.joins.iter().any(|join| join.keyword == "FULL JOIN") {
            return error("MySQL view queries do not support FULL JOIN".to_owned());
        }
        if dialect != Dialect::PostgreSQL && self.offset.is_some() && self.limit.is_none() {
            return error(format!("`offset` needs a `limit` in {}", D::PREFIX));
        }

        let items = self.select.iter().zip(columns).map(|(item, column)| {
            let mut sql = item.sql::<D>();
            sql.push(" AS ").push_name(column, D::QUOTE);
            sql
        });
        let mut sql = ConstSql::from("SELECT ");
        sql.append(ConstSql::join(items, ", "));
        if let Some(table) = &self.from {
            sql.push(" FROM ").append(table_name::<D>(table, D::QUOTE));
        }
        for join in &self.joins {
            sql.push(&format!(" {} ", join.keyword))
                .append(table_name::<D>(&join.table, D::QUOTE));
            if let Some(condition) = &join.condition {
                sql.push(" ON ").append(condition.sql::<D>());
            }
        }
        if let Some(filter) = &self.filter {
            sql.push(" WHERE ").append(filter.sql::<D>());
        }
        if !self.group_by.is_empty() {
            let columns = self.group_by.iter().map(Column::sql::<D>);
            sql.push(" GROUP BY ").append(ConstSql::join(columns, ", "));
        }
        if let Some(having) = &self.having {
            sql.push(" HAVING ").append(having.sql::<D>());
        }
        if !self.order_by.is_empty() {
            let keys = self.order_by.iter().map(|key| {
                let mut sql = key.expr.sql::<D>();
                sql.push(key.direction);
                sql
            });
            sql.push(" ORDER BY ").append(ConstSql::join(keys, ", "));
        }
        for (keyword, count) in [("LIMIT", self.limit), ("OFFSET", self.offset)] {
            if let Some(count) = count {
                sql.push(&format!(" {keyword} {count}"));
            }
        }
        Ok(sql)
    }

    /// Code that never runs, in which the compiler checks the tables and the
    /// arguments of every function.
    pub fn check<D: TableDialect>(&self) -> TokenStream {
        let exprs = self
            .select
            .iter()
            .chain(self.joins.iter().filter_map(|join| join.condition.as_ref()))
            .chain(&self.filter)
            .chain(&self.having)
            .chain(self.order_by.iter().map(|key| &key.expr))
            .map(Expr::check::<D>);
        let columns = self.group_by.iter().map(|Column(path)| path);
        let tables = self
            .from
            .iter()
            .chain(self.joins.iter().map(|join| &join.table));
        let function = format_ident!("_check_view_query");
        quote! {
            const _: () = {
                #[allow(unused)]
                fn #function() {
                    #(let _ = #tables::new();)*
                    #(let _ = #exprs;)*
                    #(let _ = &#columns;)*
                }
            };
        }
    }
}
