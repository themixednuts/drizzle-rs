//! Shared helper functions for procedural macro code generation.
//!
//! Used by every dialect's macros so they parse attributes and fields the same
//! way.

use syn::{Data, DeriveInput, Error, Expr, ExprPath, Field, Fields, Meta, Result};

/// Create an `ExprPath` with an UPPERCASE ident but preserving the original span.
///
/// This is used to preserve IDE hover documentation while normalizing attribute names.
///
/// # Example
///
/// ```rust
/// # use syn::parse_str;
/// # let ident: syn::Ident = parse_str("primary").unwrap();
/// // Original: #[column(primary)]
/// let path = syn::ExprPath {
///     attrs: vec![],
///     qself: None,
///     path: syn::Ident::new("PRIMARY", ident.span()).into(),
/// };
/// assert_eq!(path.path.segments[0].ident.to_string(), "PRIMARY");
/// ```
pub fn make_uppercase_path(original_ident: &syn::Ident, uppercase_name: &str) -> ExprPath {
    let new_ident = syn::Ident::new(uppercase_name, original_ident.span());
    ExprPath {
        attrs: vec![],
        qself: None,
        path: new_ident.into(),
    }
}

/// Reads the accessor name of `relation = "..."` or `many_to_many = "..."`.
///
/// `key` is the attribute key, lowercase, for the error. The name becomes a
/// generated method, so it must be a Rust identifier.
pub fn parse_relation_name(value: &Expr, key: &str) -> Result<String> {
    let Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(lit_str),
        ..
    }) = value
    else {
        return Err(Error::new_spanned(
            value,
            format!("{key} requires a string literal, e.g. {key} = \"authored\""),
        ));
    };
    let name = lit_str.value();
    if syn::parse_str::<syn::Ident>(&name).is_err() {
        return Err(Error::new_spanned(
            lit_str,
            format!("{key} = \"{name}\" must be a valid Rust identifier"),
        ));
    }
    Ok(name)
}

/// Parse column reference from field attributes, looking for `#[column(Table::field)]`.
///
/// This is used by `FromRow` derives to map struct fields to specific table columns,
/// which is especially useful for JOIN queries where multiple tables may have
/// columns with the same name.
///
/// # Example
///
/// ```rust
/// # use syn::parse_quote;
/// # let field: syn::Field = parse_quote! {
///     #[column(Users::id)]
///     user_id: i32
/// # };
/// // Expected payload extracted from #[column(...)]
/// let expr_path: syn::ExprPath = parse_quote!(Users::id);
/// assert_eq!(expr_path.path.segments.len(), 2);
/// # let _ = field;
/// ```
pub fn parse_column_reference(field: &Field) -> Option<ExprPath> {
    for attr in &field.attrs {
        if let Some(ident) = attr.path().get_ident()
            && ident == "column"
            && let Meta::List(meta_list) = &attr.meta
            && let Ok(Expr::Path(expr_path)) = syn::parse2::<Expr>(meta_list.tokens.clone())
        {
            return Some(expr_path);
        }
    }
    None
}

/// Extract struct fields from a `DeriveInput`, returning the fields and whether it's a tuple struct.
///
/// # Returns
///
/// - `Ok((fields, is_tuple))` - The punctuated fields and a boolean indicating if it's a tuple struct
/// - `Err(_)` - If the input is not a struct or is a unit struct
///
/// # Errors
///
/// Returns an error if:
/// - The input is a unit struct (no fields)
/// - The input is not a struct (enum or union)
pub fn extract_struct_fields(
    input: &DeriveInput,
) -> Result<(&syn::punctuated::Punctuated<Field, syn::token::Comma>, bool)> {
    let struct_name = &input.ident;
    match &input.data {
        Data::Struct(data_struct) => match &data_struct.fields {
            Fields::Named(fields) => Ok((&fields.named, false)),
            Fields::Unnamed(fields) => Ok((&fields.unnamed, true)),
            Fields::Unit => Err(Error::new_spanned(
                struct_name,
                "FromRow cannot be derived for unit structs",
            )),
        },
        _ => Err(Error::new_spanned(
            struct_name,
            "FromRow can only be derived for structs",
        )),
    }
}
