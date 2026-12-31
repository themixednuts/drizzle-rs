use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{
    Expr, LitStr, Result,
    parse::{Parse, ParseStream},
};

/// The arguments of `sql!`.
pub enum SQLInput {
    /// `sql!("SELECT * FROM {table}")`
    StringLiteral(LitStr),
    /// `sql!("SELECT * FROM {} WHERE {} = {}", table, column, value)`
    Printf { template: LitStr, args: Vec<Expr> },
}

impl Parse for SQLInput {
    fn parse(input: ParseStream) -> Result<Self> {
        let template = input.parse::<LitStr>()?;

        if input.peek(syn::Token![,]) {
            input.parse::<syn::Token![,]>()?;

            let mut args = Vec::new();

            if !input.is_empty() {
                args.push(input.parse::<Expr>()?);

                while input.peek(syn::Token![,]) {
                    input.parse::<syn::Token![,]>()?;
                    if !input.is_empty() {
                        args.push(input.parse::<Expr>()?);
                    }
                }
            }

            Ok(Self::Printf { template, args })
        } else {
            Ok(Self::StringLiteral(template))
        }
    }
}

/// A piece of the template.
#[derive(Clone)]
enum SQLSegment {
    /// Text, which becomes `SQL::raw(...)`.
    Text(String),
    /// An expression in braces, or a positional argument.
    Expression(Box<Expr>),
}

impl std::fmt::Debug for SQLSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => f.debug_tuple("Text").field(text).finish(),
            Self::Expression(_) => f.debug_tuple("Expression").field(&"<expr>").finish(),
        }
    }
}

/// Splits the template. Each `{}` takes the next of `positional_args`.
fn parse_template_with_args(
    template: &str,
    positional_args: Option<&[Expr]>,
) -> Result<Vec<SQLSegment>> {
    let mut segments = Vec::new();
    let mut chars = template.chars().peekable();
    let mut current_text = String::new();
    let mut arg_index = 0;

    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    current_text.push('{');
                    continue;
                }

                if !current_text.is_empty() {
                    segments.push(SQLSegment::Text(current_text.clone()));
                    current_text.clear();
                }

                let mut expr_content = String::new();
                let mut brace_count = 1;

                for inner_ch in chars.by_ref() {
                    match inner_ch {
                        '{' => {
                            brace_count += 1;
                            expr_content.push(inner_ch);
                        }
                        '}' => {
                            brace_count -= 1;
                            if brace_count == 0 {
                                break;
                            }
                            expr_content.push(inner_ch);
                        }
                        _ => expr_content.push(inner_ch),
                    }
                }

                if brace_count != 0 {
                    return Err(syn::Error::new(
                        Span::call_site(),
                        "unmatched `{` in sql!() template; use `{{` to emit a literal brace",
                    ));
                }

                if expr_content.is_empty() {
                    if let Some(args) = positional_args {
                        if arg_index >= args.len() {
                            return Err(syn::Error::new(
                                Span::call_site(),
                                format!(
                                    "not enough arguments for sql!() template: expected at least {}, got {}",
                                    arg_index + 1,
                                    args.len()
                                ),
                            ));
                        }
                        segments.push(SQLSegment::Expression(Box::new(args[arg_index].clone())));
                        arg_index += 1;
                    } else {
                        return Err(syn::Error::new(
                            Span::call_site(),
                            "empty `{}` in sql!() template; pass arguments after the template string, or use a named expression like `{<expr>}`",
                        ));
                    }
                } else {
                    let expr: Expr = syn::parse_str(&expr_content).map_err(|e| {
                        syn::Error::new(
                            Span::call_site(),
                            format!("invalid expression in sql!() template: {e}"),
                        )
                    })?;

                    segments.push(SQLSegment::Expression(Box::new(expr)));
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    current_text.push('}');
                    continue;
                }

                return Err(syn::Error::new(
                    Span::call_site(),
                    "unmatched `}` in sql!() template; use `}}` to emit a literal brace",
                ));
            }
            _ => current_text.push(ch),
        }
    }

    if !current_text.is_empty() {
        segments.push(SQLSegment::Text(current_text));
    }

    if let Some(args) = positional_args
        && arg_index != args.len()
    {
        return Err(syn::Error::new(
            Span::call_site(),
            format!(
                "too many arguments for sql!() template: expected {}, got {}",
                arg_index,
                args.len()
            ),
        ));
    }

    Ok(segments)
}

fn parse_template(template: &str) -> Result<Vec<SQLSegment>> {
    parse_template_with_args(template, None)
}

pub fn sql_impl(input: SQLInput) -> Result<TokenStream> {
    let segments = match input {
        SQLInput::StringLiteral(template) => {
            let template_str = template.value();
            parse_template(&template_str)?
        }
        SQLInput::Printf { template, args } => {
            let template_str = template.value();
            parse_template_with_args(&template_str, Some(&args))?
        }
    };

    if segments.is_empty() {
        return Ok(quote! {
            drizzle::core::SQL::empty()
        });
    }

    let mut segment_tokens = Vec::new();

    for segment in segments {
        match segment {
            SQLSegment::Text(text) => {
                if !text.is_empty() {
                    segment_tokens.push(quote! {
                        drizzle::core::SQL::raw(#text)
                    });
                }
            }
            SQLSegment::Expression(expr) => {
                segment_tokens.push(quote! {
                    drizzle::core::ToSQL::to_sql(&#expr)
                });
            }
        }
    }

    if segment_tokens.len() == 1 {
        return Ok(segment_tokens.into_iter().next().expect("checked len == 1"));
    }

    let mut iter = segment_tokens.into_iter();
    let mut result = iter.next().expect("segment_tokens is non-empty");

    for segment in iter {
        result = quote! {
            #result.append(#segment)
        };
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_template() {
        let segments = parse_template("SELECT * FROM {users}").unwrap();
        assert_eq!(segments.len(), 2);

        match &segments[0] {
            SQLSegment::Text(text) => assert_eq!(text, "SELECT * FROM "),
            _ => panic!("Expected text segment"),
        }

        match &segments[1] {
            SQLSegment::Expression(expr) => {
                // Check that it's a path expression with identifier "users"
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments.len(), 1);
                    assert_eq!(path.path.segments[0].ident.to_string(), "users");
                } else {
                    panic!("Expected path expression");
                }
            }
            _ => panic!("Expected expression segment"),
        }
    }

    #[test]
    fn test_parse_multiple_expressions() {
        let segments = parse_template("SELECT {column} FROM {table} WHERE {condition}").unwrap();
        println!("Segments: {:#?}", segments);
        assert_eq!(segments.len(), 6);

        match &segments[0] {
            SQLSegment::Text(text) => assert_eq!(text, "SELECT "),
            _ => panic!("Expected text segment"),
        }

        match &segments[1] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "column");
                }
            }
            _ => panic!("Expected expression segment"),
        }

        match &segments[2] {
            SQLSegment::Text(text) => assert_eq!(text, " FROM "),
            _ => panic!("Expected text segment"),
        }

        match &segments[3] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "table");
                }
            }
            _ => panic!("Expected expression segment"),
        }

        match &segments[4] {
            SQLSegment::Text(text) => assert_eq!(text, " WHERE "),
            _ => panic!("Expected text segment"),
        }

        match &segments[5] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "condition");
                }
            }
            _ => panic!("Expected expression segment"),
        }
    }

    #[test]
    fn test_parse_escaped_braces() {
        let segments = parse_template("SELECT {{literal}} FROM {table}").unwrap();
        assert_eq!(segments.len(), 2);

        match &segments[0] {
            SQLSegment::Text(text) => assert_eq!(text, "SELECT {literal} FROM "),
            _ => panic!("Expected text segment"),
        }
    }

    #[test]
    fn test_parse_nested_braces() {
        let segments = parse_template("SELECT {func({inner})} FROM {table}").unwrap();
        println!("Nested segments: {:#?}", segments);
        assert_eq!(segments.len(), 4);

        match &segments[0] {
            SQLSegment::Text(text) => assert_eq!(text, "SELECT "),
            _ => panic!("Expected text segment"),
        }

        match &segments[1] {
            SQLSegment::Expression(_expr) => {
                // This would be a function call expression - just verify it parsed
                // The exact structure is complex for function calls
            }
            _ => panic!("Expected expression segment"),
        }

        match &segments[2] {
            SQLSegment::Text(text) => assert_eq!(text, " FROM "),
            _ => panic!("Expected text segment"),
        }

        match &segments[3] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "table");
                }
            }
            _ => panic!("Expected expression segment"),
        }
    }

    #[test]
    fn test_unmatched_braces() {
        assert!(parse_template("SELECT {unclosed FROM table").is_err());
        assert!(parse_template("SELECT closed} FROM table").is_err());
    }

    #[test]
    fn test_parse_printf_style() {
        use syn::parse_str;

        // Test printf-style parsing
        let args = vec![
            parse_str::<Expr>("table").unwrap(),
            parse_str::<Expr>("table.id").unwrap(),
            parse_str::<Expr>("42").unwrap(),
        ];

        let segments =
            parse_template_with_args("SELECT * FROM {} WHERE {} = {}", Some(&args)).unwrap();
        assert_eq!(segments.len(), 6);

        match &segments[0] {
            SQLSegment::Text(text) => assert_eq!(text, "SELECT * FROM "),
            _ => panic!("Expected text segment"),
        }

        match &segments[1] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "table");
                } else {
                    panic!("Expected path expression");
                }
            }
            _ => panic!("Expected expression segment"),
        }

        match &segments[2] {
            SQLSegment::Text(text) => assert_eq!(text, " WHERE "),
            _ => panic!("Expected text segment"),
        }

        match &segments[3] {
            SQLSegment::Expression(expr) => {
                // This should be table.id field access
                assert!(matches!(&**expr, Expr::Field(_)));
            }
            _ => panic!("Expected expression segment"),
        }

        match &segments[4] {
            SQLSegment::Text(text) => assert_eq!(text, " = "),
            _ => panic!("Expected text segment"),
        }

        match &segments[5] {
            SQLSegment::Expression(expr) => {
                if let Expr::Lit(lit) = &**expr {
                    if let syn::Lit::Int(int_lit) = &lit.lit {
                        assert_eq!(int_lit.base10_digits(), "42");
                    } else {
                        panic!("Expected integer literal");
                    }
                } else {
                    panic!("Expected literal expression");
                }
            }
            _ => panic!("Expected expression segment"),
        }
    }

    #[test]
    fn test_printf_argument_count_validation() {
        use syn::parse_str;

        // Test too few arguments
        let args = vec![parse_str::<Expr>("table").unwrap()];
        let result = parse_template_with_args("SELECT * FROM {} WHERE {} = {}", Some(&args));
        assert!(result.is_err());

        // Test too many arguments
        let args = vec![
            parse_str::<Expr>("table").unwrap(),
            parse_str::<Expr>("column").unwrap(),
            parse_str::<Expr>("value").unwrap(),
            parse_str::<Expr>("extra").unwrap(),
        ];
        let result = parse_template_with_args("SELECT * FROM {} WHERE {} = {}", Some(&args));
        assert!(result.is_err());

        // Test exact match should work
        let args = vec![
            parse_str::<Expr>("table").unwrap(),
            parse_str::<Expr>("column").unwrap(),
            parse_str::<Expr>("value").unwrap(),
        ];
        let result = parse_template_with_args("SELECT * FROM {} WHERE {} = {}", Some(&args));
        assert!(result.is_ok());
    }

    #[test]
    fn test_mixed_named_and_positional() {
        use syn::parse_str;

        // Test mixing named expressions and positional arguments
        let args = vec![
            parse_str::<Expr>("users").unwrap(),
            parse_str::<Expr>("42").unwrap(),
        ];

        let segments =
            parse_template_with_args("SELECT * FROM {} WHERE {id} = {}", Some(&args)).unwrap();
        assert_eq!(segments.len(), 6);

        // First {} should be replaced with "users"
        match &segments[1] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "users");
                }
            }
            _ => panic!("Expected expression segment"),
        }

        // {id} should be parsed as named expression
        match &segments[3] {
            SQLSegment::Expression(expr) => {
                if let Expr::Path(path) = &**expr {
                    assert_eq!(path.path.segments[0].ident.to_string(), "id");
                }
            }
            _ => panic!("Expected expression segment"),
        }

        // Second {} should be replaced with "42"
        match &segments[5] {
            SQLSegment::Expression(expr) => {
                if let Expr::Lit(_) = &**expr {
                    // This is the literal 42
                } else {
                    panic!("Expected literal expression");
                }
            }
            _ => panic!("Expected expression segment"),
        }
    }
}
