//! What the commands print first.

use crate::config::Config;
use crate::output;

/// Prints the `Database: <name>` line when the config holds more than one
/// database. No-op on single-database configs.
pub fn print_db_header(config: &Config, db_name: Option<&str>) {
    if !config.is_single_database() {
        let name = db_name.unwrap_or("(default)");
        println!("  {}: {}", output::label("Database"), name);
    }
}
