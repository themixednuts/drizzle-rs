//! Index structs: `struct UsersEmailIdx(Users::email);`.

use drizzle_types::Dialect;
use proc_macro2::Ident;
use syn::parse::ParseStream;
use syn::{Error, ExprPath, Field, Fields, Path, Result, Type};

use super::foreign_key::split_column;
use super::{Key, default_name, parse_keys};

/// The name of an index that has no explicit one: its struct's in snake case.
/// PostgreSQL's ends with `_idx`, unless it already ends like the name of an
/// index.
#[must_use]
pub fn index_name(ident: &Ident, dialect: Dialect) -> String {
    let name = default_name(ident);
    if dialect != Dialect::PostgreSQL || name.ends_with("_idx") || name.ends_with("_index") {
        name
    } else {
        format!("{name}_idx")
    }
}

/// `fields` of the index struct `ident`, if it is a struct, with the table
/// columns they name. All of them belong to one table, which is returned with
/// them.
///
/// # Errors
///
/// When the struct is not a tuple struct of at least one column, its columns
/// belong to several tables, or one has an attribute that indexes do not.
pub fn index_columns<'a>(
    ident: &Ident,
    fields: Option<&'a Fields>,
) -> Result<(Path, Vec<(&'a Field, ExprPath)>)> {
    let Some(Fields::Unnamed(fields)) = fields else {
        return Err(Error::new_spanned(
            ident,
            "an index is a tuple struct such as `struct UsersEmailIdx(Users::email);`",
        ));
    };

    let mut table: Option<Path> = None;
    let mut columns = Vec::new();
    for field in &fields.unnamed {
        check_attributes(field)?;
        let (column_table, column) = table_column(&field.ty)?;
        match &table {
            None => table = Some(column_table),
            Some(table) if *table == column_table => {}
            Some(_) => {
                return Err(Error::new_spanned(
                    column,
                    "all columns of an index must belong to the same table",
                ));
            }
        }
        columns.push((field, column));
    }

    let table =
        table.ok_or_else(|| Error::new_spanned(ident, "an index must have at least one column"))?;
    Ok((table, columns))
}

/// Rejects attributes that would have no effect.
fn check_attributes(field: &Field) -> Result<()> {
    for attr in &field.attrs {
        if attr.path().is_ident("column") {
            return Err(Error::new_spanned(
                attr,
                "`#[column(...)]` belongs on the table's field, not on the column of an index",
            ));
        }
    }
    Ok(())
}

/// A dialect's `#[index(...)]` on a column of an index.
pub trait IndexColumnKeys: Default {
    const KEYS: &'static [&'static str];

    /// Reads one key. Returns `false` for a key that the dialect lacks.
    ///
    /// # Errors
    ///
    /// When its value is wrong or it conflicts with another key.
    fn key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool>;

    /// Reads every `#[index(...)]` attribute of `field`.
    ///
    /// # Errors
    ///
    /// When a key is unknown, has a wrong value or conflicts with another.
    fn from_field(field: &Field) -> Result<Self> {
        let mut attrs = Self::default();
        for attr in &field.attrs {
            if attr.path().is_ident("index") {
                attr.parse_args_with(|input: ParseStream<'_>| {
                    parse_keys(input, "indexed column option", Self::KEYS, |key, input| {
                        attrs.key(key, input)
                    })
                })?;
            }
        }
        Ok(attrs)
    }
}

/// The table and the path of an index's column. The table is every segment
/// but the last, so `schema::Users::email` keeps its module.
fn table_column(column: &Type) -> Result<(Path, ExprPath)> {
    if let Type::Path(column) = column
        && column.qself.is_none()
        && let Some((table, _)) = split_column(&column.path)
    {
        let column = ExprPath {
            attrs: Vec::new(),
            qself: None,
            path: column.path.clone(),
        };
        return Ok((table, column));
    }
    Err(Error::new_spanned(
        column,
        "index columns must be paths such as `Users::email`",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn default_names() {
        let name = |ident, dialect| index_name(&ident, dialect);
        assert_eq!(
            name(parse_quote!(IdxUsersEmail), Dialect::SQLite),
            "idx_users_email"
        );
        assert_eq!(
            name(parse_quote!(UsersEmailIdx), Dialect::PostgreSQL),
            "users_email_idx"
        );
        assert_eq!(
            name(parse_quote!(UsersEmailIndex), Dialect::PostgreSQL),
            "users_email_index"
        );
        assert_eq!(
            name(parse_quote!(UsersEmail), Dialect::PostgreSQL),
            "users_email_idx"
        );
        assert_eq!(
            name(parse_quote!(UsersEmail), Dialect::MySQL),
            "users_email"
        );
    }

    #[test]
    fn columns_belong_to_one_table() {
        let columns = |item: syn::ItemStruct| {
            index_columns(&item.ident, Some(&item.fields))
                .map(|(_, columns)| columns.len())
                .map_err(|error| error.to_string())
        };
        assert_eq!(
            columns(parse_quote!(
                struct A(schema::Users::id, schema::Users::name);
            )),
            Ok(2)
        );
        for item in [
            parse_quote!(
                struct A(Users::id, Posts::id);
            ),
            parse_quote!(
                struct A(id);
            ),
            parse_quote!(
                struct A();
            ),
            parse_quote!(
                struct A(#[column(unique)] Users::id);
            ),
            parse_quote!(
                struct A {
                    id: Users::id,
                }
            ),
        ] {
            assert!(columns(item).is_err());
        }
    }
}
