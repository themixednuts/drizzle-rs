//! Shared error messages for `SQLite` macro generation.
//!
//! Centralizes error strings to ensure consistency across driver implementations
//! and simplify maintenance.

/// Error messages for type conversion
pub mod conversion {
    #[cfg_attr(
        not(any(feature = "rusqlite", feature = "libsql", feature = "turso")),
        allow(dead_code)
    )]
    pub const REFERENCE_TYPE_UNSUPPORTED: &str = "Reference types (&str, &[u8]) are not supported.\n\
         \n\
         Use owned types instead:\n\
         - &str -> String\n\
         - &[u8] -> Vec<u8>";
}
