//! The rules for a whole table, once its attributes are read.
//!
//! The macros and the schema file parser apply the same rules, so the parser
//! rejects what would not compile.

use drizzle_types::Dialect;
use proc_macro2::Ident;
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::{Error, Result};

use super::default::Literal;
use super::{ColumnAttributes, ColumnKeys, ForeignKey, TableAttributes, default_name, type_name};

/// Collects errors, to report all of them at once.
#[derive(Debug, Default)]
pub struct Errors(Option<Error>);

impl Errors {
    pub fn push(&mut self, error: Error) {
        match &mut self.0 {
            Some(errors) => errors.combine(error),
            None => self.0 = Some(error),
        }
    }

    /// The result's value; its error is collected.
    pub fn ok<T>(&mut self, result: Result<T>) -> Option<T> {
        result.map_err(|error| self.push(error)).ok()
    }

    /// The errors so far, if there are any.
    ///
    /// # Errors
    ///
    /// The collected errors.
    pub fn finish(&mut self) -> Result<()> {
        self.0.take().map_or(Ok(()), Err)
    }

    fn reject_repeated(&mut self, columns: &[Ident]) {
        for (index, column) in columns.iter().enumerate() {
            if columns[..index].contains(column) {
                self.push(Error::new(
                    column.span(),
                    format!("`{column}` is already in this list of columns"),
                ));
            }
        }
    }
}

/// A field of a table with what its attributes say.
pub struct ColumnDeclaration<'a, D: ColumnKeys> {
    pub ident: &'a Ident,
    pub column_name: &'a str,
    /// Whether the field is an `Option`.
    pub is_nullable: bool,
    pub attrs: &'a ColumnAttributes<D>,
    pub storage: &'a D::Storage,
}

impl<D: ColumnKeys> ColumnDeclaration<'_, D> {
    /// An error if the default is a literal that the column cannot hold.
    pub(super) fn check_default(
        &self,
        sql_type: &str,
        holds: impl FnOnce(&Literal) -> bool,
    ) -> Result<()> {
        let Some(default) = &self.attrs.default else {
            return Ok(());
        };
        if default.literal().is_none_or(|literal| holds(&literal)) {
            return Ok(());
        }
        let value = default.expr.to_token_stream().to_string();
        Err(Error::new_spanned(
            &default.expr,
            format!(
                "`{}` is {sql_type}, which cannot hold the default `{}`",
                self.ident,
                value.replace("- ", "-")
            ),
        ))
    }

    /// An error if the default of a column of enums is a literal that cannot be
    /// a variant: its name, or its number, which MySQL does not store.
    pub(super) fn check_enum_default(&self) -> Result<()> {
        self.check_default("an enum", |literal| match literal {
            Literal::Text(_) => true,
            Literal::Integer(_) => D::DIALECT != Dialect::MySQL,
            _ => false,
        })
    }

    pub(super) fn error(&self, message: impl std::fmt::Display) -> Error {
        Error::new(self.ident.span(), message)
    }
}

/// Checks the columns of a table or view against each other.
///
/// # Errors
///
/// When two columns have the same name, the generated code would have two items
/// of one name, or a primary key can be NULL.
pub fn check_columns<D: ColumnKeys>(columns: &[ColumnDeclaration<'_, D>]) -> Result<()> {
    let is_same_name = |a: &str, b: &str| match D::DIALECT {
        Dialect::PostgreSQL => a == b,
        Dialect::SQLite | Dialect::MySQL => a.eq_ignore_ascii_case(b),
    };
    let mut errors = Errors::default();
    for (index, column) in columns.iter().enumerate() {
        if let Some(first) = columns[..index]
            .iter()
            .find(|first| is_same_name(first.column_name, column.column_name))
        {
            errors.push(column.error(format!(
                "column `{}` is already the field `{}`",
                column.column_name, first.ident
            )));
        }
        let type_name = type_name(&column.ident.unraw().to_string());
        if let Some(first) = columns[..index]
            .iter()
            .find(|first| super::type_name(&first.ident.unraw().to_string()) == type_name)
        {
            errors.push(column.error(format!(
                "the columns of `{}` and `{}` would both have the type `{type_name}`; rename one \
                 of the fields and keep the column's name with `#[column(name = \"...\")]`",
                first.ident, column.ident,
            )));
        }
        let taken = [
            ("new", "the function that makes the table"),
            ("TABLE_NAME", "the constant with the table's name"),
        ];
        for (name, item) in taken {
            if column.ident == name {
                errors.push(column.error(format!(
                    "`{name}` is {item}; rename the field and keep the column's name with \
                     `#[column(name = \"{name}\")]`"
                )));
            }
        }
        if column.attrs.primary && column.is_nullable {
            errors.push(
                column.error(
                    "a primary-key column cannot be `Option<T>`: primary keys are never NULL",
                ),
            );
        }
    }
    errors.finish()
}

/// A table with what its attributes say.
pub struct TableDeclaration<'a, D: ColumnKeys> {
    pub ident: &'a Ident,
    pub columns: Vec<ColumnDeclaration<'a, D>>,
    /// Of the fields, then of the table.
    pub foreign_keys: &'a [ForeignKey],
    pub attrs: &'a TableAttributes<D::TableKeys>,
}

impl<D: ColumnKeys> TableDeclaration<'_, D> {
    /// The columns of the given fields.
    pub(super) fn columns_of<'f>(
        &self,
        fields: &'f [Ident],
    ) -> impl Iterator<Item = (&'f Ident, &ColumnDeclaration<'_, D>)> {
        fields.iter().filter_map(|field| {
            let column = self.columns.iter().find(|column| column.ident == field)?;
            Some((field, column))
        })
    }

    /// Checks that the table has columns, and those that constraints name.
    ///
    /// # Errors
    ///
    /// When there is no column, or a constraint names a field the table does not have, names one
    /// twice or cannot do what its keys say.
    pub fn check_constraints(&self) -> Result<()> {
        let mut errors = Errors::default();
        if self.columns.is_empty() {
            errors.push(Error::new(
                self.ident.span(),
                format!("`{}` needs at least one column", self.ident),
            ));
        }
        if default_name(self.ident) == "drizzle" {
            errors.push(Error::new(
                self.ident.span(),
                "the columns would be in a module `drizzle`, which hides the crate; rename the \
                 struct and keep the table's name with `name = \"drizzle\"`",
            ));
        }
        let uniques = self.attrs.unique.iter().map(|unique| &unique.columns);
        let keys = self.foreign_keys.iter();
        for fields in uniques.chain(keys.clone().map(|key| &key.columns)) {
            for field in fields {
                if !self.columns.iter().any(|column| column.ident == field) {
                    errors.push(Error::new(
                        field.span(),
                        format!("`{}` has no field `{field}`", self.ident),
                    ));
                }
            }
            errors.reject_repeated(fields);
        }
        for key in keys.clone() {
            errors.reject_repeated(&key.target_columns);
        }
        errors.finish()?;

        for key in keys.filter(|key| key.options.sets_null()) {
            for (_, column) in self.columns_of(&key.columns) {
                if !column.is_nullable {
                    errors.push(column.error(
                        "SET_NULL needs a foreign key whose columns can be NULL: make the \
                         field an `Option<T>`, or choose another action",
                    ));
                }
            }
        }
        if let Some(name) = &self.attrs.primary_key_name
            && !self.columns.iter().any(|column| column.attrs.primary)
        {
            errors.push(Error::new(
                self.ident.span(),
                format!(
                    "`primary_key(name = \"{name}\")` names the primary key, but no field is \
                     `#[column(primary)]`"
                ),
            ));
        }
        errors.finish()
    }

    /// Checks what the dialect's tables cannot have.
    ///
    /// # Errors
    ///
    /// When the database would reject the table.
    pub fn check_dialect(&self) -> Result<()> {
        let mut errors = Errors::default();
        D::check_table(self, &mut errors);
        errors.finish()
    }
}
