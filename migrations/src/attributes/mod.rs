//! The attributes of the schema macros: `#[SQLiteTable(...)]`,
//! `#[column(...)]`, `#[PostgresIndex(...)]` and the others.
//!
//! The macros and the [schema file parser](crate::parser) read attributes
//! with these types, so both accept the same keys and report the same errors.
//!
//! An attribute is a list of keys: a flag (`primary`), a value
//! (`name = "users"`) or a list (`columns(a, b)`). [`parse_keys`] reads such
//! a list and [`Key`] reads what follows a key.

use std::fmt::Display;
use std::str::FromStr;

use drizzle_types::Dialect;
use drizzle_types::sqlite::ddl::built_in_collation;
use heck::ToSnakeCase;
use proc_macro2::{Ident, Span};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseBuffer, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Attribute, Error, Expr, ExprLit, Lit, LitInt, LitStr, Meta, Result, Token};

mod check;
mod column;
mod default;
mod foreign_key;
mod index;
pub mod mysql;
pub mod postgres;
mod rust_type;
pub mod sqlite;
mod table;
mod view;

pub use check::{ColumnDeclaration, Errors, TableDeclaration, check_columns};
pub use column::{ColumnAttributes, ColumnKeys, GeneratedColumn};
pub use default::ColumnDefault;
pub use foreign_key::{ForeignKey, ForeignKeyOptions, Reference, RelationNames};
pub use index::{IndexColumnKeys, index_columns, index_name};
pub use rust_type::{RustType, capacity, option_inner, vec_inner};
pub use table::{CheckConstraint, TableAttributes, TableKeys, UniqueConstraint};
pub use view::{ViewAttributes, ViewKeys, ViewSelect};

/// An attribute key. Keys are case-insensitive.
///
/// Each key has a constant of the same name in the dialect's `attrs` module,
/// which holds its documentation. The macros refer to that constant at the
/// key's position, so an editor shows the documentation there.
pub struct Key {
    ident: Ident,
    /// The key in upper case, or the spelling it is an alias of.
    name: String,
    /// Constants of the values read with the key, such as `CASCADE`.
    markers: Vec<Ident>,
}

impl Parse for Key {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        if !input.peek(syn::Ident::peek_any) {
            return Err(input.error("expected an attribute name"));
        }
        let ident = input.call(Ident::parse_any)?;
        let name = ident.unraw().to_string().to_ascii_uppercase();
        Ok(Self {
            ident,
            name,
            markers: Vec::new(),
        })
    }
}

impl Key {
    /// The key in upper case.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The key as it is written.
    pub const fn ident(&self) -> &Ident {
        &self.ident
    }

    /// The key in lower case, as the docs and errors write it.
    fn lower(&self) -> String {
        self.name.to_ascii_lowercase()
    }

    /// Treats the key as another spelling of `name`.
    pub fn alias_of(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    /// Refers to the constant `name` where `ident` is written.
    pub fn mark(&mut self, ident: &Ident, name: &str) {
        self.markers.push(Ident::new(name, ident.span()));
    }

    /// An error at the key.
    pub fn error(&self, message: impl Display) -> Error {
        Error::new(self.ident.span(), message)
    }

    /// Sets a flag, which can be written once.
    ///
    /// # Errors
    ///
    /// When the flag is set already.
    pub fn flag(&self, slot: &mut bool) -> Result<()> {
        if std::mem::replace(slot, true) {
            return Err(self.set_twice());
        }
        Ok(())
    }

    /// Stores the key's value, which can be given once.
    ///
    /// # Errors
    ///
    /// When there is a value already.
    pub fn set<T>(&self, slot: &mut Option<T>, value: T) -> Result<()> {
        if slot.replace(value).is_some() {
            return Err(self.set_twice());
        }
        Ok(())
    }

    fn set_twice(&self) -> Error {
        self.error(format!("`{}` is set twice", self.lower()))
    }

    /// Reads `= value`.
    ///
    /// # Errors
    ///
    /// When there is no value, or it is not a `T`.
    pub fn value<T: Parse>(&self, input: ParseStream<'_>) -> Result<T> {
        if !input.peek(Token![=]) {
            return Err(self.error(format!("`{0}` requires a value: `{0} = ...`", self.lower())));
        }
        input.parse::<Token![=]>()?;
        input.parse()
    }

    /// Reads `= expression`. A fragment that a `macro_rules!` macro passes on,
    /// such as `$name:literal`, is what it stands for.
    ///
    /// # Errors
    ///
    /// When there is no value, or it is no expression.
    pub fn expr(&self, input: ParseStream<'_>) -> Result<Expr> {
        let mut value = self.value::<Expr>(input)?;
        while let Expr::Group(group) = value {
            value = *group.expr;
        }
        Ok(value)
    }

    /// Reads `= "text"`, which cannot be empty.
    ///
    /// # Errors
    ///
    /// When the value is not a string literal, or empty.
    pub fn string(&self, input: ParseStream<'_>) -> Result<String> {
        Ok(self.string_literal(input)?.value())
    }

    fn string_literal(&self, input: ParseStream<'_>) -> Result<LitStr> {
        match self.expr(input)? {
            Expr::Lit(ExprLit {
                lit: Lit::Str(literal),
                ..
            }) => self.not_empty(literal),
            other => Err(Error::new_spanned(
                other,
                format!(
                    "`{0}` requires a string literal: `{0} = \"...\"`",
                    self.lower()
                ),
            )),
        }
    }

    fn not_empty(&self, literal: LitStr) -> Result<LitStr> {
        if literal.value().trim().is_empty() {
            return Err(Error::new(
                literal.span(),
                format!("`{}` cannot be empty", self.lower()),
            ));
        }
        Ok(literal)
    }

    /// Reads `= "word"`, which must be one of `words` in any case. Returns the
    /// value `words` gives it.
    ///
    /// # Errors
    ///
    /// When the value is not one of `words`.
    pub fn word<T: Copy>(&self, input: ParseStream<'_>, words: &[(&str, T)]) -> Result<T> {
        let literal = self.string_literal(input)?;
        let value = literal.value();
        words
            .iter()
            .find(|(word, _)| word.eq_ignore_ascii_case(&value))
            .map(|(_, value)| *value)
            .ok_or_else(|| {
                let words: Vec<_> = words
                    .iter()
                    .map(|(word, _)| format!("\"{word}\""))
                    .collect();
                Error::new(
                    literal.span(),
                    format!("`{}` must be one of {}", self.lower(), words.join(", ")),
                )
            })
    }

    /// Reads a name written `= Ident` or `= "text"`. The identifier comes
    /// with it, if the name is one.
    ///
    /// # Errors
    ///
    /// When the value is something else.
    pub fn ident_or_string(&self, input: ParseStream<'_>) -> Result<(String, Option<Ident>)> {
        match self.expr(input)? {
            Expr::Lit(ExprLit {
                lit: Lit::Str(literal),
                ..
            }) => Ok((self.not_empty(literal)?.value(), None)),
            Expr::Path(path) if path.path.get_ident().is_some() => {
                let ident = path.path.get_ident().cloned();
                Ok((ident.iter().map(ToString::to_string).collect(), ident))
            }
            other => Err(Error::new_spanned(
                other,
                format!(
                    "`{0}` requires a name: `{0} = NAME` or `{0} = \"name\"`",
                    self.lower()
                ),
            )),
        }
    }

    /// Reads the name of a SQLite collation. The built-in ones have a
    /// constant; another name is one the application registers, kept as it is
    /// written.
    fn collation(&mut self, input: ParseStream<'_>) -> Result<String> {
        let (name, ident) = self.ident_or_string(input)?;
        let (Some(built_in), Some(ident)) = (built_in_collation(&name), ident) else {
            return Ok(name);
        };
        self.mark(&ident, built_in);
        Ok(built_in.to_owned())
    }

    /// Reads the name of a generated method, so it must be a Rust identifier.
    fn accessor_name(&self, input: ParseStream<'_>) -> Result<String> {
        let literal = self.string_literal(input)?;
        let name = literal.value();
        if syn::parse_str::<Ident>(&name).is_err() {
            return Err(Error::new(
                literal.span(),
                format!(
                    "`{} = \"{name}\"` must be a valid Rust identifier",
                    self.lower()
                ),
            ));
        }
        Ok(name)
    }

    /// The value of `literal`, a number of the key's.
    fn number<T: FromStr + PartialOrd + Display>(&self, literal: &LitInt, max: T) -> Result<T> {
        match literal.base10_digits().parse() {
            Ok(value) if value <= max => Ok(value),
            _ => Err(Error::new(
                literal.span(),
                format!("`{}` takes a number up to {max}", self.lower()),
            )),
        }
    }

    /// Reads a parenthesized list, such as `columns(a, b)`.
    ///
    /// # Errors
    ///
    /// When there is no list.
    pub fn list<'a>(&self, input: &ParseBuffer<'a>) -> Result<ParseBuffer<'a>> {
        if !input.peek(syn::token::Paren) {
            return Err(self.error(format!(
                "`{0}` requires arguments: `{0}(...)`",
                self.lower()
            )));
        }
        let content;
        syn::parenthesized!(content in input);
        Ok(content)
    }

    /// Reads a parenthesized list of at least one identifier.
    fn idents(&self, input: ParseStream<'_>) -> Result<Vec<Ident>> {
        let list = self.list(input)?;
        let idents = Punctuated::<Ident, Token![,]>::parse_terminated(&list)?;
        if idents.is_empty() {
            return Err(self.error(format!("`{}` requires at least one column", self.lower())));
        }
        Ok(idents.into_iter().collect())
    }

    /// Reads the parenthesized keys of a list such as `check(expr = "...")`.
    fn keys(
        &mut self,
        input: ParseStream<'_>,
        keys: &[&str],
        read: impl FnMut(&mut Key, ParseStream<'_>) -> Result<bool>,
    ) -> Result<()> {
        let list = self.list(input)?;
        let markers = parse_keys(&list, &format!("`{}` argument", self.lower()), keys, read)?;
        self.markers.extend(markers);
        Ok(())
    }

    /// Reads a referential action, written as `= SET_NULL` or
    /// `= "SET NULL"`, and returns its SQL spelling.
    fn referential_action(
        &mut self,
        input: ParseStream<'_>,
        dialect: Dialect,
    ) -> Result<&'static str> {
        const ACTIONS: [&str; 5] = [
            "CASCADE",
            "SET NULL",
            "RESTRICT",
            "NO ACTION",
            "SET DEFAULT",
        ];
        let value = self.expr(input)?;
        let (text, ident) = match &value {
            Expr::Lit(ExprLit {
                lit: Lit::Str(literal),
                ..
            }) => (literal.value(), None),
            Expr::Path(path) => {
                let ident = path.path.get_ident();
                (ident.map(ToString::to_string).unwrap_or_default(), ident)
            }
            _ => (String::new(), None),
        };
        let text = text.trim().to_ascii_uppercase().replace('_', " ");
        let Some(action) = ACTIONS.into_iter().find(|action| *action == text) else {
            let actions = if dialect == Dialect::MySQL {
                "CASCADE, SET_NULL, RESTRICT, NO_ACTION"
            } else {
                "CASCADE, SET_NULL, RESTRICT, NO_ACTION, SET_DEFAULT"
            };
            return Err(Error::new_spanned(
                value,
                format!("`{}` must be one of {actions}", self.lower()),
            ));
        };
        if action == "SET DEFAULT" && dialect == Dialect::MySQL {
            return Err(Error::new_spanned(
                value,
                "InnoDB rejects SET DEFAULT referential actions",
            ));
        }
        if let Some(ident) = ident {
            self.mark(ident, &action.replace(' ', "_"));
        }
        Ok(action)
    }
}

/// The name in the database of the struct or field `ident`, when it has no
/// explicit one: the Rust name in snake case.
#[must_use]
pub fn default_name(ident: &Ident) -> String {
    ident.unraw().to_string().to_snake_case()
}

/// `name` in upper camel case, as every type that a column or a relation gives
/// spells it.
///
/// Underscores that keep two names apart stay: `a1` and `a_1` give `A1` and
/// `A_1`.
#[must_use]
pub fn type_name(name: &str) -> String {
    let mut type_name = String::with_capacity(name.len());
    let mut previous = '_';
    let mut chars = name.chars().peekable();
    while let Some(char) = chars.next() {
        let joins_words =
            char == '_' && previous != '_' && chars.peek().is_some_and(|next| next.is_alphabetic());
        if previous == '_' {
            type_name.extend(char.to_uppercase());
        } else if !joins_words {
            type_name.push(char);
        }
        previous = char;
    }
    type_name
}

/// The value the database has for an enum's variant: its name.
#[must_use]
pub fn variant_label(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// The text of the doc comments in `attrs`.
#[must_use]
pub fn doc_comment(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| {
            let Meta::NameValue(doc) = &attr.meta else {
                return None;
            };
            let Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) = &doc.value
            else {
                return None;
            };
            let text = text.value();
            Some(text.strip_prefix(' ').unwrap_or(&text).to_owned())
        })
        .collect();
    Some(lines.join("\n")).filter(|comment| !comment.is_empty())
}

/// Reads comma-separated keys until the input ends.
///
/// `read` reads what follows a key and returns whether it knows the key.
/// `kind` and `keys` name the attribute and its keys in the error for one it
/// does not know. Returns the names of the documentation constants of the
/// keys, each at the position of its key.
///
/// # Errors
///
/// When a key is unknown or `read` rejects it.
pub fn parse_keys(
    input: ParseStream<'_>,
    kind: &str,
    keys: &[&str],
    mut read: impl FnMut(&mut Key, ParseStream<'_>) -> Result<bool>,
) -> Result<Vec<Ident>> {
    let mut markers = Vec::new();
    while !input.is_empty() {
        let mut key = input.parse::<Key>()?;
        if !read(&mut key, input)? {
            return Err(key.error(unknown_key(kind, &key.ident.to_string(), keys)));
        }
        if !input.is_empty() {
            if !input.peek(Token![,]) {
                return Err(input.error(format!("unexpected input after `{}`", key.lower())));
            }
            input.parse::<Token![,]>()?;
        }
        markers.push(Ident::new(&key.name, key.ident.span()));
        markers.append(&mut key.markers);
    }
    Ok(markers)
}

/// "unknown `kind` `key`", with the closest valid key as a suggestion, or the
/// valid keys when none is close.
fn unknown_key(kind: &str, key: &str, keys: &[&str]) -> String {
    closest_key(key, keys).map_or_else(
        || {
            format!(
                "unknown {kind} `{key}`; expected one of: {}",
                keys.join(", ")
            )
        },
        |suggestion| format!("unknown {kind} `{key}`; did you mean `{suggestion}`?"),
    )
}

/// The key closest to `input` by edit distance, when it is close enough to be
/// a likely typo.
fn closest_key<'a>(input: &str, keys: &[&'a str]) -> Option<&'a str> {
    let input = input.to_ascii_lowercase();
    keys.iter()
        .map(|key| (edit_distance(&input, key), *key))
        .filter(|(distance, key)| *distance <= (input.len().max(key.len()) / 3).max(1))
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, key)| key)
}

/// The Levenshtein distance between two strings.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, a_char) in a.chars().enumerate() {
        let mut current = vec![i + 1; b.len() + 1];
        for (j, b_char) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(a_char != *b_char);
            current[j + 1] = substitution.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        previous = current;
    }
    previous[b.len()]
}

/// The first position in `markers`, for an error about the whole attribute.
fn first_position(markers: &[Ident]) -> Span {
    markers.first().map_or_else(Span::call_site, Ident::span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse::Parser;

    fn read(tokens: &str) -> Result<(Option<String>, bool, Vec<String>)> {
        let mut name = None;
        let mut strict = false;
        let markers = (|input: ParseStream<'_>| {
            parse_keys(
                input,
                "test attribute",
                &["name", "strict"],
                |key, input| {
                    match key.name() {
                        "NAME" => key.set(&mut name, key.string(input)?)?,
                        "STRICT" => key.flag(&mut strict)?,
                        _ => return Ok(false),
                    }
                    Ok(true)
                },
            )
        })
        .parse_str(tokens)?;
        let markers = markers.iter().map(ToString::to_string).collect();
        Ok((name, strict, markers))
    }

    fn error(tokens: &str) -> String {
        read(tokens).unwrap_err().to_string()
    }

    #[test]
    fn keys_are_case_insensitive_and_marked() {
        let (name, strict, markers) = read("Name = \"users\", strict,").unwrap();
        assert_eq!(name.as_deref(), Some("users"));
        assert!(strict);
        assert_eq!(markers, ["NAME", "STRICT"]);
    }

    #[test]
    fn type_names() {
        for (name, expected) in [
            ("name", "Name"),
            ("created_at", "CreatedAt"),
            ("a1", "A1"),
            ("a_1", "A_1"),
            ("_1", "_1"),
            ("_private", "_Private"),
            ("type_", "Type_"),
            ("a__b", "A__B"),
            ("self_", "Self_"),
        ] {
            assert_eq!(type_name(name), expected);
        }
    }

    #[test]
    fn mistakes_name_the_key() {
        assert_eq!(error("name"), "`name` requires a value: `name = ...`");
        assert_eq!(
            error("name = 5"),
            "`name` requires a string literal: `name = \"...\"`"
        );
        assert_eq!(error("name = \"\""), "`name` cannot be empty");
        assert_eq!(error("strict, STRICT"), "`strict` is set twice");
        assert_eq!(error("strict = true"), "unexpected input after `strict`");
        assert_eq!(
            error("strct"),
            "unknown test attribute `strct`; did you mean `strict`?"
        );
        assert_eq!(
            error("wat"),
            "unknown test attribute `wat`; expected one of: name, strict"
        );
    }
}
