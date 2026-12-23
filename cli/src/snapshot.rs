//! Shared handling of schema-parser diagnostics for commands that build a
//! snapshot from schema files (`generate`, `push`, `export`).

use crate::error::CliError;
use crate::output;
use drizzle_migrations::parser::ParseResult;

/// Prints parser warnings and fails on parser errors.
///
/// The parser emits entities best-effort even for source it could not fully
/// interpret; generating migrations from a half-understood schema turns
/// parser confusion into destructive DDL, so hard errors must stop the
/// command.
///
/// # Errors
///
/// Returns [`CliError::SchemaParse`] listing every error in `result`.
pub fn surface_parse_diagnostics(result: &ParseResult) -> Result<(), CliError> {
    for warning in &result.warnings {
        println!("{}", output::warning(&format!("schema parse: {warning}")));
    }

    if result.errors.is_empty() {
        Ok(())
    } else {
        Err(CliError::SchemaParse(result.errors.join("\n  ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_parse_diagnostics_errors_on_broken_source() {
        use drizzle_migrations::parser::SchemaParser;

        let result = SchemaParser::parse("#[SQLiteTable]\npub struct Broken {");
        let error = surface_parse_diagnostics(&result)
            .expect_err("hard parse failures must stop the command");
        assert!(matches!(error, CliError::SchemaParse(_)));
    }
}
