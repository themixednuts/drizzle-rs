//! Reading the fields of `FromRow` structs.

use syn::{Data, DeriveInput, Error, Expr, ExprPath, Field, Fields, Result};

/// The column that `#[column(Table::field)]` on a field names.
pub fn parse_column_reference(field: &Field) -> Option<ExprPath> {
    column_references(field).next()?.ok()
}

fn column_references(field: &Field) -> impl Iterator<Item = Result<ExprPath>> {
    let attrs = field.attrs.iter();
    attrs
        .filter(|attr| attr.path().is_ident("column"))
        .map(|attr| {
            column_path(attr.parse_args()?)
                .ok_or_else(|| Error::new_spanned(attr, "expected `#[column(Table::field)]`"))
        })
}

fn column_path(expr: Expr) -> Option<ExprPath> {
    match expr {
        Expr::Path(path) if path.path.segments.len() > 1 => Some(path),
        // A fragment of a `macro_rules!`.
        Expr::Group(group) => column_path(*group.expr),
        _ => None,
    }
}

/// The struct's fields, and whether it is a tuple struct.
///
/// # Errors
///
/// When the input is no struct with fields, or a field has a `#[column(...)]`
/// that is not one path of a column.
pub fn extract_struct_fields(
    input: &DeriveInput,
) -> Result<(&syn::punctuated::Punctuated<Field, syn::token::Comma>, bool)> {
    let error = |message| Err(Error::new_spanned(&input.ident, message));
    let Data::Struct(data) = &input.data else {
        return error("FromRow can only be derived for structs");
    };
    let (fields, is_tuple) = match &data.fields {
        Fields::Named(fields) => (&fields.named, false),
        Fields::Unnamed(fields) => (&fields.unnamed, true),
        Fields::Unit => return error("FromRow cannot be derived for unit structs"),
    };
    for field in fields {
        let references = column_references(field).collect::<Result<Vec<_>>>()?;
        if let [_, second, ..] = &*references {
            return Err(Error::new_spanned(second, "a field reads one column"));
        }
    }
    Ok((fields, is_tuple))
}
