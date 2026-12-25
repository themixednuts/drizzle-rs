//! SQL that is a `const` in the expansion.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

/// SQL built from text and from constants only the expansion knows, such as
/// the name of a table another macro generates.
///
/// Its tokens are a `&'static str` constant expression.
#[derive(Clone, Default)]
pub struct ConstSql {
    parts: Vec<TokenStream>,
    /// Text after the last part.
    text: String,
}

impl ConstSql {
    pub fn push(&mut self, text: &str) -> &mut Self {
        self.text.push_str(text);
        self
    }

    /// Adds a `&'static str` constant expression.
    pub fn push_const(&mut self, expr: impl ToTokens) -> &mut Self {
        self.end_text();
        self.parts.push(expr.to_token_stream());
        self
    }

    /// Adds a name, a `&'static str` constant expression, between two `quote`s.
    pub fn push_name(&mut self, name: impl ToTokens, quote: char) -> &mut Self {
        let const_format = super::paths::const_format();
        let [quote, doubled] = [quote.to_string(), format!("{quote}{quote}")];
        self.push(&quote)
            .push_const(quote!(#const_format::str_replace!(#name, #quote, #doubled)))
            .push(&quote)
    }

    /// The name between two `quote`s.
    pub fn quoted(self, quote: char) -> Self {
        if self.parts.is_empty() {
            let name = self.text.replace(quote, &format!("{quote}{quote}"));
            return format!("{quote}{name}{quote}").into();
        }
        let mut sql = Self::default();
        sql.push_name(self, quote);
        sql
    }

    pub fn append(&mut self, other: Self) -> &mut Self {
        if other.parts.is_empty() {
            return self.push(&other.text);
        }
        self.end_text();
        self.parts.extend(other.parts);
        self.push(&other.text)
    }

    /// The parts with `separator` between them.
    pub fn join(parts: impl IntoIterator<Item = Self>, separator: &str) -> Self {
        let mut joined = Self::default();
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                joined.push(separator);
            }
            joined.append(part);
        }
        joined
    }

    fn end_text(&mut self) {
        if !self.text.is_empty() {
            self.parts
                .push(std::mem::take(&mut self.text).into_token_stream());
        }
    }
}

impl From<&str> for ConstSql {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<String> for ConstSql {
    fn from(text: String) -> Self {
        Self {
            parts: Vec::new(),
            text,
        }
    }
}

impl ToTokens for ConstSql {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let Self { parts, text } = self;
        if parts.is_empty() {
            text.to_tokens(tokens);
            return;
        }
        let const_format = super::paths::const_format();
        let text = (!text.is_empty()).then_some(text);
        tokens.extend(quote!(#const_format::concatcp!(#(#parts,)* #text)));
    }
}
