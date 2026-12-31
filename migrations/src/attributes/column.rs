//! `#[column(...)]` on a table's or view's fields.

use drizzle_types::Dialect;
use proc_macro2::{Ident, Span};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::{Error, Expr, Field, LitStr, Meta, Result, Token, Type};

use super::check::{Errors, TableDeclaration};
use super::default::ColumnDefault;
use super::foreign_key::{ForeignKeyOptions, Reference};
use super::{Key, RustType, TableKeys, default_name, parse_keys};

/// What a dialect adds to the keys every `#[column(...)]` accepts.
pub trait ColumnKeys: Clone + Default {
    const DIALECT: Dialect;
    /// Names the attribute in errors.
    const KIND: &'static str;
    /// The keys [`Self::parse_key`] reads.
    const KEYS: &'static [&'static str];
    /// How the dialect stores a column.
    type Storage: Clone + Default;
    /// The dialect's keys in the table attribute.
    type TableKeys: TableKeys;

    /// Reads a key and returns whether it is one of the dialect's.
    ///
    /// # Errors
    ///
    /// When the key's value is wrong, or the dialect rejects the key.
    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool>;

    /// Why the keys read so far cannot be combined, if they cannot.
    fn conflict(column: &ColumnAttributes<Self>) -> Option<&'static str>;

    /// Adds the keys that others imply.
    fn finish(_column: &mut ColumnAttributes<Self>) {}

    /// Decides how to store a field of type `ty`, or what is in its `Option`.
    /// `rust_type` reads a type; one that drizzle was not built to convert is
    /// [`RustType::Other`].
    ///
    /// # Errors
    ///
    /// When the type that the attributes name cannot hold the field's values.
    fn storage(
        column: &ColumnAttributes<Self>,
        ty: &Type,
        rust_type: impl Fn(&Type) -> RustType,
    ) -> Result<Self::Storage>;

    /// Rejects what the database would, once every field is read.
    fn check_table(_table: &TableDeclaration<'_, Self>, _errors: &mut Errors) {}
}

/// The keys of a field's `#[column(...)]` attributes.
#[derive(Clone, Debug, Default)]
pub struct ColumnAttributes<D> {
    name: Option<String>,
    pub primary: bool,
    pub unique: bool,
    pub default: Option<ColumnDefault>,
    pub default_fn: Option<Expr>,
    pub generated: Option<GeneratedColumn>,
    pub check: Option<String>,
    pub collate: Option<String>,
    pub reference: Option<Reference>,
    /// The keys' documentation constants.
    pub markers: Vec<Ident>,
    /// The dialect's own keys.
    pub dialect: D,
    /// Part of `reference` once every key is read.
    foreign_key: ForeignKeyOptions,
    /// The first key that needs a `references`.
    foreign_key_option: Option<(Span, String)>,
}

/// A generated column: `generated(stored, "price * quantity")`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedColumn {
    pub expression: String,
    /// `true` for `STORED`, `false` for `VIRTUAL`.
    pub stored: bool,
}

const KEYS: &[&str] = &[
    "primary",
    "primary_key",
    "unique",
    "name",
    "default",
    "default_fn",
    "generated",
    "check",
    "collate",
    "references",
    "fk_name",
];

impl<D: ColumnKeys> ColumnAttributes<D> {
    /// Reads every `#[column(...)]` attribute of `field`.
    ///
    /// # Errors
    ///
    /// When a key is unknown, has a wrong value or conflicts with another.
    pub fn from_field(field: &Field) -> Result<Self> {
        let mut attrs = Self::default();
        let keys = [KEYS, ForeignKeyOptions::keys(D::DIALECT), D::KEYS].concat();
        for attr in &field.attrs {
            // A key belongs in `#[column(...)]`, not in an attribute of its own.
            if let Some(key) = attr.path().get_ident().map(ToString::to_string)
                && keys.iter().any(|known| known.eq_ignore_ascii_case(&key))
            {
                return Err(Error::new_spanned(
                    attr,
                    format!("`{key}` is a key of the column attribute: write `#[column({key})]`"),
                ));
            }
            // `#[column]` alone changes nothing.
            if attr.path().is_ident("column") && !matches!(attr.meta, Meta::Path(_)) {
                attr.parse_args_with(|input: ParseStream<'_>| attrs.parse(input, &keys))?;
            }
        }
        match (&mut attrs.reference, attrs.foreign_key_option.take()) {
            (Some(reference), _) => reference.options = std::mem::take(&mut attrs.foreign_key),
            (None, Some((span, key))) => {
                return Err(Error::new(
                    span,
                    format!(
                        "`{key}` belongs to a foreign key; add the column it references: \
                         `references = Table::column`"
                    ),
                ));
            }
            (None, None) => {}
        }
        D::finish(&mut attrs);
        Ok(attrs)
    }

    /// The column's name in the database: the `name` key, or the field's name
    /// in snake case.
    pub fn column_name(&self, field: &Ident) -> String {
        self.name.clone().unwrap_or_else(|| default_name(field))
    }

    /// The enum variant that the default names, when the column stores an enum
    /// or its type may be one. `Type::Variant` is no SQL, so only that names a
    /// variant of a type that `may_be_enum`.
    pub(super) fn enum_default(&self, is_enum: bool, may_be_enum: bool) -> Option<String> {
        let default = self.default.as_ref()?;
        (is_enum || (may_be_enum && matches!(default.expr, Expr::Path(_))))
            .then(|| default.variant())
            .flatten()
    }

    fn parse(&mut self, input: ParseStream<'_>, keys: &[&'static str]) -> Result<()> {
        let markers = parse_keys(input, D::KIND, keys, |key, input| {
            let known = self.dialect.parse_key(key, input)? || self.parse_key(key, input)?;
            if known && let Some(conflict) = self.conflict() {
                return Err(key.error(conflict));
            }
            Ok(known)
        })?;
        self.markers.extend(markers);
        Ok(())
    }

    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool> {
        match key.name() {
            "PRIMARY" | "PRIMARY_KEY" => {
                key.alias_of("PRIMARY");
                key.flag(&mut self.primary)?;
            }
            "UNIQUE" => key.flag(&mut self.unique)?,
            "NAME" => key.set(&mut self.name, key.string(input)?)?,
            "DEFAULT" => {
                let default = ColumnDefault::new(key.expr(input)?, D::DIALECT)?;
                key.set(&mut self.default, default)?;
            }
            "DEFAULT_FN" => key.set(&mut self.default_fn, key.value(input)?)?,
            "GENERATED" => {
                let generated = key.list(input)?.call(GeneratedColumn::parse)?;
                key.set(&mut self.generated, generated)?;
            }
            "CHECK" => key.set(&mut self.check, key.string(input)?)?,
            "COLLATE" => {
                let (mut name, ident) = key.ident_or_string(input)?;
                // The collations SQLite has have a constant; another name is
                // one the application registers, kept as it is written.
                if let Some(ident) = ident
                    && D::DIALECT == Dialect::SQLite
                    && let Some(built_in) = ["BINARY", "NOCASE", "RTRIM"]
                        .into_iter()
                        .find(|built_in| built_in.eq_ignore_ascii_case(&name))
                {
                    key.mark(&ident, built_in);
                    built_in.clone_into(&mut name);
                }
                key.set(&mut self.collate, name)?;
            }
            "REFERENCES" => key.set(&mut self.reference, Reference::new(key.expr(input)?)?)?,
            _ => {
                if key.name() == "FK_NAME" {
                    key.set(&mut self.foreign_key.name, key.string(input)?)?;
                } else if !self.foreign_key.parse_key(key, input, D::DIALECT)? {
                    return Ok(false);
                }
                self.foreign_key_option
                    .get_or_insert_with(|| (key.ident().span(), key.lower()));
            }
        }
        Ok(true)
    }

    fn conflict(&self) -> Option<&'static str> {
        let values = [
            self.default.is_some(),
            self.default_fn.is_some(),
            self.generated.is_some(),
        ];
        if values.into_iter().filter(|set| *set).count() > 1 {
            return Some(
                "a column takes its value from one of `default` (a DEFAULT in the database), \
                 `default_fn` (a Rust function called on insert) or `generated`",
            );
        }
        D::conflict(self)
    }
}

impl GeneratedColumn {
    /// `STORED` or `VIRTUAL`.
    pub const fn kind(&self) -> &'static str {
        if self.stored { "STORED" } else { "VIRTUAL" }
    }

    /// Reads `stored, "expression"`.
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        const USAGE: &str =
            "expected `generated(stored, \"expression\")` or `generated(virtual, \"expression\")`";
        // `virtual` is a reserved word.
        let kind = input
            .call(Ident::parse_any)
            .map_err(|error| Error::new(error.span(), USAGE))?;
        let stored = match kind.to_string().to_ascii_lowercase().as_str() {
            "stored" => true,
            "virtual" => false,
            _ => return Err(Error::new(kind.span(), USAGE)),
        };
        let expression = input
            .parse::<Token![,]>()
            .and_then(|_| input.parse::<LitStr>())
            .map_err(|error| Error::new(error.span(), USAGE))?;
        input.parse::<Option<Token![,]>>()?;
        if !input.is_empty() {
            return Err(input.error(USAGE));
        }
        Ok(Self {
            expression: expression.value(),
            stored,
        })
    }
}
