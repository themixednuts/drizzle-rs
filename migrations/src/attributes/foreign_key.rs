//! Foreign keys, declared on a field with `references = Table::column` or on
//! the table with `foreign_key(columns(...), references(Table, ...))`.

use drizzle_types::Dialect;
use proc_macro2::Ident;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::{Error, Expr, Path, Result, Token};

use super::Key;

/// The accessor names a foreign key gives the relational query API.
#[derive(Clone, Debug, Default)]
pub struct RelationNames {
    /// `relation = "..."`: the accessor that loads the declaring table's rows
    /// from the referenced table.
    pub relation: Option<String>,
    /// `many_to_many = "..."`: the accessor the referenced table gets to the
    /// other side of a link table.
    pub many_to_many: Option<String>,
}

/// What a field and a table say the same way about a foreign key.
#[derive(Clone, Debug, Default)]
pub struct ForeignKeyOptions {
    /// The explicit constraint name; `None` derives one.
    pub name: Option<String>,
    /// The `ON DELETE` action in its SQL spelling (`"SET NULL"`).
    pub on_delete: Option<&'static str>,
    /// The `ON UPDATE` action in its SQL spelling.
    pub on_update: Option<&'static str>,
    deferrable: bool,
    pub initially_deferred: bool,
    pub relations: RelationNames,
}

impl ForeignKeyOptions {
    /// Whether the check can wait until the transaction commits, which
    /// `initially_deferred` implies.
    pub const fn is_deferrable(&self) -> bool {
        self.deferrable || self.initially_deferred
    }

    /// Whether a referential action is `SET NULL`.
    pub fn sets_null(&self) -> bool {
        self.on_delete == Some("SET NULL") || self.on_update == Some("SET NULL")
    }

    /// The keys [`Self::parse_key`] reads.
    pub(super) const fn keys(dialect: Dialect) -> &'static [&'static str] {
        match dialect {
            Dialect::PostgreSQL => &[
                "on_delete",
                "on_update",
                "relation",
                "many_to_many",
                "deferrable",
                "initially_deferred",
            ],
            Dialect::SQLite => &[
                "on_delete",
                "on_update",
                "relation",
                "many_to_many",
                "initially_deferred",
            ],
            Dialect::MySQL => &["on_delete", "on_update", "relation", "many_to_many"],
        }
    }

    /// Reads a key and returns whether it is one of these options.
    pub(super) fn parse_key(
        &mut self,
        key: &mut Key,
        input: ParseStream<'_>,
        dialect: Dialect,
    ) -> Result<bool> {
        match key.name() {
            "ON_DELETE" => {
                let action = key.referential_action(input, dialect)?;
                key.set(&mut self.on_delete, action)?;
            }
            "ON_UPDATE" => {
                let action = key.referential_action(input, dialect)?;
                key.set(&mut self.on_update, action)?;
            }
            "RELATION" => key.set(&mut self.relations.relation, key.accessor_name(input)?)?,
            "MANY_TO_MANY" => {
                key.set(&mut self.relations.many_to_many, key.accessor_name(input)?)?;
            }
            "DEFERRABLE" if dialect == Dialect::PostgreSQL => key.flag(&mut self.deferrable)?,
            "DEFERRABLE" if dialect == Dialect::SQLite => {
                return Err(key.error(
                    "SQLite only defers a foreign key that is `initially_deferred`; \
                     `PRAGMA defer_foreign_keys` defers the others",
                ));
            }
            "DEFERRABLE" | "INITIALLY_DEFERRED" if dialect == Dialect::MySQL => {
                return Err(key.error("MySQL foreign keys are not deferrable"));
            }
            "INITIALLY_DEFERRED" => key.flag(&mut self.initially_deferred)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// The foreign key of one field: `references = Table::column`.
#[derive(Clone, Debug)]
pub struct Reference {
    /// The path of the referenced table's struct.
    pub table: Path,
    pub column: Ident,
    pub options: ForeignKeyOptions,
}

impl Reference {
    /// The foreign key that the reference makes of `field`.
    #[must_use]
    pub fn foreign_key(&self, field: &Ident) -> ForeignKey {
        ForeignKey {
            columns: vec![field.clone()],
            target: self.table.clone(),
            target_columns: vec![self.column.clone()],
            options: self.options.clone(),
        }
    }

    /// The reference that `value`, `Table::column`, names.
    pub(super) fn new(value: Expr) -> Result<Self> {
        if let Expr::Path(path) = &value
            && path.qself.is_none()
            && let Some((table, column)) = split_column(&path.path)
        {
            return Ok(Self {
                table,
                column,
                options: ForeignKeyOptions::default(),
            });
        }
        Err(Error::new_spanned(
            value,
            "`references` must name a column by its table's struct and its field: \
             `Table::column`",
        ))
    }
}

/// Splits `schema::Users::email` into the table's path and the field.
pub(super) fn split_column(path: &Path) -> Option<(Path, Ident)> {
    if path.segments.len() < 2 || path.segments.iter().any(|part| !part.arguments.is_none()) {
        return None;
    }
    let mut table = path.clone();
    let column = table.segments.pop()?.into_value().ident;
    // The last segment has no `::` after it.
    table.segments.pop_punct();
    Some((table, column))
}

/// A table-level `foreign_key(...)`.
#[derive(Clone, Debug)]
pub struct ForeignKey {
    pub columns: Vec<Ident>,
    /// The path of the referenced table's struct.
    pub target: Path,
    pub target_columns: Vec<Ident>,
    pub options: ForeignKeyOptions,
}

impl ForeignKey {
    /// Reads the arguments of `key`, which is `foreign_key`.
    pub(super) fn parse(key: &mut Key, input: ParseStream<'_>, dialect: Dialect) -> Result<Self> {
        let mut columns = None;
        let mut target = None;
        let mut options = ForeignKeyOptions::default();
        let keys = [
            &["columns", "references", "name"],
            ForeignKeyOptions::keys(dialect),
        ]
        .concat();
        key.keys(input, &keys, |key, input| {
            match key.name() {
                "COLUMNS" => {
                    key.set(&mut columns, key.idents(input)?)?;
                    key.alias_of("FOREIGN_KEY");
                }
                "REFERENCES" => key.set(&mut target, key.list(input)?.call(parse_target)?)?,
                "NAME" => key.set(&mut options.name, key.string(input)?)?,
                _ => return options.parse_key(key, input, dialect),
            }
            Ok(true)
        })?;
        let (Some(columns), Some((target, target_columns))) = (columns, target) else {
            return Err(key.error(
                "a foreign key needs its columns and the ones it references: \
                 `foreign_key(columns(a, b), references(Table, a, b))`",
            ));
        };
        if columns.len() != target_columns.len() {
            return Err(key.error("a foreign key must have as many columns as it references"));
        }
        Ok(Self {
            columns,
            target,
            target_columns,
            options,
        })
    }
}

/// Reads `Table, column, ...`.
fn parse_target(input: ParseStream<'_>) -> Result<(Path, Vec<Ident>)> {
    let table = input.call(Path::parse_mod_style)?;
    if !input.is_empty() {
        input.parse::<Token![,]>()?;
    }
    let columns = Punctuated::<Ident, Token![,]>::parse_terminated(input)?;
    if columns.is_empty() {
        return Err(Error::new_spanned(
            table,
            "`references` requires at least one column after the table",
        ));
    }
    Ok((table, columns.into_iter().collect()))
}
