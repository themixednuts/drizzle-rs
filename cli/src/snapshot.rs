//! Shared handling of schema-parser diagnostics for commands that build a
//! snapshot from schema files (`generate`, `push`, `export`).

use crate::commands::overrides;
use crate::config::DatabaseConfig;
use crate::error::CliError;
use crate::output;
use drizzle_migrations::parser::{ParseResult, SchemaParser};

/// Reads and parses the schema files of `db`, or those that `schema_override`
/// names.
///
/// # Errors
///
/// Returns [`CliError`] if there are no schema files, or one cannot be read or
/// has parse errors.
pub fn parse_schema_files(
    db: &DatabaseConfig,
    schema_override: Option<&[String]>,
) -> Result<ParseResult, CliError> {
    let schema_files = overrides::resolve_schema_files(db, schema_override)?;
    if schema_files.is_empty() {
        return Err(CliError::NoSchemaFiles(overrides::resolve_schema_display(
            db,
            schema_override,
        )));
    }

    println!(
        "  {} {} schema file(s)",
        output::label("Parsing"),
        schema_files.len()
    );

    let sources = schema_files.into_iter().map(|path| {
        let source = std::fs::read_to_string(&path)
            .map_err(|e| CliError::IoError(format!("Failed to read {}: {}", path.display(), e)))?;
        Ok((path, source))
    });
    let parse_result = SchemaParser::parse_files(sources.collect::<Result<Vec<_>, CliError>>()?);
    surface_parse_diagnostics(&parse_result)?;
    Ok(parse_result)
}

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
fn surface_parse_diagnostics(result: &ParseResult) -> Result<(), CliError> {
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
        let result = SchemaParser::parse("#[SQLiteTable]\npub struct Broken {");
        let error = surface_parse_diagnostics(&result)
            .expect_err("hard parse failures must stop the command");
        assert!(matches!(error, CliError::SchemaParse(_)));
    }
}
