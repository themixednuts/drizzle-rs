//! SQL type definitions shared by the drizzle crates.
//!
//! - [`sql`]: what the SQL type markers can do at compile time ([`DataType`],
//!   [`Compatible`], [`Assignable`], [`Numeric`], [`Textual`], ...). Also
//!   re-exported at the crate root.
//! - [`sqlite`], [`postgres`], [`mysql`]: each dialect's type markers, column
//!   types and DDL definitions.
//! - [`Dialect`]: names a database.
//! - [`MigrationTracking`], [`ConfigValue`]: migration settings.
//!
//! # Features
//!
//! - `std` (default): standard library support.
//! - `alloc`: `no_std` with an allocator. Without `std` or `alloc`, only
//!   [`Dialect`] is available.
//! - `serde`: serialization for the DDL types, and `Deserialize` for
//!   [`ConfigValue`].
//! - `schemars`: JSON Schema for [`ConfigValue`].
//! - `col16`, `col32`, `col64`, `col128`, `col200`: allow row-value tuples of
//!   up to that many columns. Without them the limit is 8.

#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(all(feature = "alloc", not(feature = "std")))]
extern crate alloc;

// The same names from `std` or, without it, from `alloc`.
#[allow(unused_imports)]
pub(crate) mod alloc_prelude {
    #[cfg(feature = "std")]
    pub use std::{
        borrow::Cow,
        boxed::Box,
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };

    #[cfg(all(feature = "alloc", not(feature = "std")))]
    pub use alloc::{
        borrow::{Cow, ToOwned},
        boxed::Box,
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };
}

mod dialect;
#[cfg(any(feature = "std", feature = "alloc"))]
mod migration;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod mysql;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod names;
#[cfg(any(feature = "std", feature = "alloc"))]
#[doc(hidden)]
pub mod parens;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod postgres;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod serde_helpers;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod sql;
#[cfg(any(feature = "std", feature = "alloc"))]
pub mod sqlite;

pub use dialect::{Dialect, DialectParseError};
#[cfg(feature = "std")]
pub use migration::ConfigValueError;
#[cfg(any(feature = "std", feature = "alloc"))]
pub use migration::{ConfigValue, MigrationTracking};
#[cfg(any(feature = "std", feature = "alloc"))]
pub use sql::*;

/// The dialect enum and each dialect's column-type and category enums.
pub mod prelude {
    pub use crate::Dialect;
    #[cfg(any(feature = "std", feature = "alloc"))]
    pub use crate::mysql::{MySQLType, MySQLTypeCategory};
    #[cfg(any(feature = "std", feature = "alloc"))]
    pub use crate::postgres::{PgTypeCategory, PostgreSQLType};
    #[cfg(any(feature = "std", feature = "alloc"))]
    pub use crate::sqlite::{SQLTypeCategory, SQLiteType};
}
