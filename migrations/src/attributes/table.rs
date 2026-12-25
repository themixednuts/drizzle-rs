//! `#[SQLiteTable(...)]`, `#[PostgresTable(...)]` and `#[MySQLTable(...)]`.

use drizzle_types::Dialect;
use proc_macro2::Ident;
use syn::Result;
use syn::Token;
use syn::parse::{Parse, ParseStream};
use syn::token::Paren;

use super::foreign_key::ForeignKey;
use super::{Key, parse_keys};

/// What a dialect adds to the keys every table attribute accepts.
pub trait TableKeys: Clone + Default {
    const DIALECT: Dialect;
    /// Names the attribute in errors.
    const KIND: &'static str;
    /// The keys [`Self::parse_key`] reads.
    const KEYS: &'static [&'static str];

    /// Reads a key and returns whether it is one of the dialect's.
    ///
    /// # Errors
    ///
    /// When the key's value is wrong, or the dialect rejects the key.
    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool>;
}

/// The keys of a table attribute.
#[derive(Clone, Debug, Default)]
pub struct TableAttributes<D> {
    pub name: Option<String>,
    /// `primary_key(name = "...")`: the primary key constraint's name.
    pub primary_key_name: Option<String>,
    pub foreign_keys: Vec<ForeignKey>,
    pub unique: Vec<UniqueConstraint>,
    pub checks: Vec<CheckConstraint>,
    /// The keys' documentation constants.
    pub markers: Vec<Ident>,
    /// The dialect's own keys.
    pub dialect: D,
}

/// A table-level `unique(...)`.
#[derive(Clone, Debug, Default)]
pub struct UniqueConstraint {
    pub columns: Vec<Ident>,
    /// The explicit constraint name; `None` derives one.
    pub name: Option<String>,
    /// PostgreSQL's `NULLS NOT DISTINCT`.
    pub nulls_not_distinct: bool,
    deferrable: bool,
    pub initially_deferred: bool,
}

/// A table-level `check(...)`.
#[derive(Clone, Debug)]
pub struct CheckConstraint {
    /// The explicit constraint name; `None` derives one.
    pub name: Option<String>,
    pub expr: String,
}

impl<D: TableKeys> Parse for TableAttributes<D> {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut attrs = Self::default();
        let has_primary_key_name = D::DIALECT != Dialect::MySQL;
        let mut keys = vec!["name", "foreign_key", "unique", "check"];
        if has_primary_key_name {
            keys.push("primary_key");
        }
        keys.extend(D::KEYS);
        attrs.markers = parse_keys(input, D::KIND, &keys, |key, input| {
            match key.name() {
                "NAME" => key.set(&mut attrs.name, key.string(input)?)?,
                "FOREIGN_KEY" => {
                    let foreign_key = ForeignKey::parse(key, input, D::DIALECT)?;
                    attrs.foreign_keys.push(foreign_key);
                }
                "UNIQUE" => attrs
                    .unique
                    .push(UniqueConstraint::parse(key, input, D::DIALECT)?),
                "CHECK" => attrs.checks.push(CheckConstraint::parse(key, input)?),
                "PRIMARY_KEY" if has_primary_key_name => {
                    let mut name = None;
                    key.keys(input, &["name"], |key, input| {
                        let known = key.name() == "NAME";
                        if known {
                            key.set(&mut name, key.string(input)?)?;
                        }
                        Ok(known)
                    })?;
                    let Some(name) = name else {
                        return Err(key.error(
                            "`primary_key` names the primary key: `primary_key(name = \"...\")`; \
                             mark its columns with `#[column(primary)]`",
                        ));
                    };
                    key.set(&mut attrs.primary_key_name, name)?;
                }
                _ => return attrs.dialect.parse_key(key, input),
            }
            Ok(true)
        })?;
        Ok(attrs)
    }
}

impl UniqueConstraint {
    /// Whether the check can wait until the transaction commits, which
    /// `initially_deferred` implies.
    pub const fn is_deferrable(&self) -> bool {
        self.deferrable || self.initially_deferred
    }

    /// Reads the arguments of `key`, which is `unique`: the columns, as
    /// `columns(a, b)` or `a, b`, and the options.
    fn parse(key: &Key, input: ParseStream<'_>, dialect: Dialect) -> Result<Self> {
        let mut unique = Self::default();
        let list = key.list(input)?;
        // A column may have the name of a key, such as `unique(name)`.
        let is_column = |input: ParseStream<'_>| !input.peek(Token![=]) && !input.peek(Paren);
        parse_keys(
            &list,
            "`unique` argument",
            &["columns", "name"],
            |key, input| {
                match key.name() {
                    "COLUMNS" if input.peek(Paren) => unique.columns.extend(key.idents(input)?),
                    "NAME" if input.peek(Token![=]) => {
                        key.set(&mut unique.name, key.string(input)?)?
                    }
                    "NULLS_NOT_DISTINCT" if dialect == Dialect::PostgreSQL => {
                        key.flag(&mut unique.nulls_not_distinct)?;
                    }
                    "DEFERRABLE" if dialect == Dialect::PostgreSQL => {
                        key.flag(&mut unique.deferrable)?
                    }
                    "INITIALLY_DEFERRED" if dialect == Dialect::PostgreSQL => {
                        key.flag(&mut unique.initially_deferred)?;
                    }
                    "NULLS_NOT_DISTINCT" | "DEFERRABLE" | "INITIALLY_DEFERRED" => {
                        return Err(key.error(format!("`{}` is a PostgreSQL option", key.lower())));
                    }
                    _ if is_column(input) => {
                        // Reject a keyword, which `parse_keys` accepts as a key.
                        syn::parse_str::<Ident>(&key.ident().to_string())
                            .map_err(|_| key.error("expected a column"))?;
                        unique.columns.push(key.ident().clone());
                    }
                    _ => return Ok(false),
                }
                Ok(true)
            },
        )?;
        if unique.columns.is_empty() {
            return Err(key.error("`unique` requires at least one column"));
        }
        Ok(unique)
    }
}

impl CheckConstraint {
    /// Reads the arguments of `key`, which is `check`.
    fn parse(key: &mut Key, input: ParseStream<'_>) -> Result<Self> {
        let mut name = None;
        let mut expr = None;
        key.keys(input, &["name", "expr"], |key, input| {
            match key.name() {
                "NAME" => key.set(&mut name, key.string(input)?)?,
                "EXPR" | "VALUE" => {
                    key.set(&mut expr, key.string(input)?)?;
                    key.alias_of("CHECK");
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        let Some(expr) = expr else {
            return Err(key.error("`check` requires an expression: `check(expr = \"score >= 0\")`"));
        };
        Ok(Self { name, expr })
    }
}
