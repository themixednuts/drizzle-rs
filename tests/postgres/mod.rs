//! PostgreSQL-specific tests
//!
//! End-to-end tests that verify database operations work correctly.

pub mod array_ops;
pub mod async_edge_cases;
pub mod bulk;
pub mod codecs;
pub mod conditions;
pub mod custom_column;
pub mod datetime_crates;
pub mod r#enum;
pub mod expr;
pub mod expressions;
pub mod for_update;
pub mod foreign_keys;
pub mod fromrow;
pub mod group_by;
pub mod index;
pub mod insert;
pub mod joins;
#[cfg(feature = "postgres-sync")]
pub mod migration_apply;
pub mod migrations;
pub mod pooler;
pub mod push_roundtrip;
#[cfg(feature = "query")]
pub mod query;
pub mod schema;
pub mod seed;
pub mod select;
pub mod setting;
pub mod shared_contracts;
pub mod subquery;
pub mod transaction;
pub mod type_inference;
pub mod types;
pub mod update;
