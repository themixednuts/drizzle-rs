//! What the dialects' macros share.
//!
//! Each dialect has a type, such as `SQLite`, whose traits say what is
//! different about it: [`table::TableDialect`] and [`view::ViewDialect`].

pub mod cfg_eval;
pub mod column_types;
pub mod const_sql;
pub mod ddl;
mod diagnostics;
pub mod driver_row;
pub mod enum_utils;
pub mod generators;
mod helpers;
pub mod index;
mod models;
pub mod names;
pub mod paths;
#[cfg(feature = "query")]
mod query;
#[cfg(feature = "query")]
mod relations;
pub mod schema;
pub mod table;
pub mod types;
pub mod view;
pub mod view_query;

pub use helpers::{extract_struct_fields, parse_column_reference};
