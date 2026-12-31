//! `#[SQLiteView(...)]`, `#[PostgresView(...)]` and `#[MySQLView(...)]`.

use proc_macro2::{Ident, TokenStream};
use syn::parse::{Parse, ParseStream};
use syn::{Expr, ExprLit, Lit, Result};

use super::{Key, first_position, parse_keys};

/// What a dialect adds to the keys every view attribute accepts.
pub trait ViewKeys: Default {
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

    /// Checks the keys together; `keys` holds the ones that were written.
    ///
    /// # Errors
    ///
    /// When a key needs another one.
    fn check(&self, keys: &[Ident]) -> Result<()> {
        let _ = keys;
        Ok(())
    }
}

/// The keys of a view attribute.
#[derive(Clone, Debug, Default)]
pub struct ViewAttributes<D> {
    pub name: Option<String>,
    /// The view's `SELECT`; an `existing` view needs none.
    pub select: Option<ViewSelect>,
    /// Whether the view is in the database already, so migrations leave it out.
    pub existing: bool,
    /// The keys' documentation constants.
    pub markers: Vec<Ident>,
    /// The dialect's own keys.
    pub dialect: D,
}

/// The `SELECT` of a view.
#[derive(Clone, Debug)]
pub enum ViewSelect {
    /// `definition = "SELECT ..."`.
    SQL(String),
    /// `definition = <expression>`: an SQL value, rendered at run time.
    Expr(Box<Expr>),
    /// `query(...)`: the query's tokens.
    Query(TokenStream),
}

impl<D: ViewKeys> Parse for ViewAttributes<D> {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut attrs = Self::default();
        let keys = [&["name", "definition", "query", "existing"], D::KEYS].concat();
        attrs.markers = parse_keys(input, D::KIND, &keys, |key, input| {
            let select = match key.name() {
                "NAME" => {
                    key.set(&mut attrs.name, key.string(input)?)?;
                    return Ok(true);
                }
                "EXISTING" => {
                    key.flag(&mut attrs.existing)?;
                    return Ok(true);
                }
                "DEFINITION" => match key.value(input)? {
                    Expr::Lit(ExprLit {
                        lit: Lit::Str(select),
                        ..
                    }) => ViewSelect::SQL(select.value()),
                    expr => ViewSelect::Expr(Box::new(expr)),
                },
                "QUERY" => ViewSelect::Query(key.list(input)?.parse()?),
                _ => return attrs.dialect.parse_key(key, input),
            };
            if attrs.select.replace(select).is_some() {
                return Err(key.error("a view has one `definition` or `query(...)`"));
            }
            Ok(true)
        })?;
        if attrs.select.is_some() && attrs.existing {
            return Err(syn::Error::new(
                first_position(&attrs.markers),
                "an `existing` view takes no `definition` or `query(...)`; \
                 the database has it already",
            ));
        }
        if attrs.select.is_none() && !attrs.existing {
            return Err(syn::Error::new(
                first_position(&attrs.markers),
                "a view needs a `definition = \"SELECT ...\"` or a `query(...)`, \
                 unless it is marked `existing`",
            ));
        }
        attrs.dialect.check(&attrs.markers)?;
        Ok(attrs)
    }
}
