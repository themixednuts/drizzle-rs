//! The PostgreSQL macros.

pub mod r#enum;
pub mod index;
pub mod policy;
pub mod rows;
pub mod schema;
pub mod table;
mod view;

pub use table::Postgres;
