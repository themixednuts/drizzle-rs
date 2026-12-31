//! SQLite snapshots, diffing, SQL generation, introspection, and codegen
//! (drizzle-kit beta v7 format).

pub mod ddl;

pub mod codegen;
pub mod collection;
pub mod diff;
pub mod introspect;
pub mod rebuild_data;
pub mod snapshot;
pub mod statements;
mod table_sql;
pub mod triggers;

pub use codegen::*;
pub use collection::*;
pub use diff::*;
pub use introspect::*;
pub use rebuild_data::*;
pub use snapshot::*;

pub use crate::collection::EntityCollection;
pub use crate::traits::{Entity, EntityKey, EntityKind};

pub use ddl::{
    CheckConstraint, Column, ForeignKey, Generated, GeneratedType, Index, IndexColumn, IndexOrigin,
    PrimaryKey, SqliteEntity, Table, UniqueConstraint, View,
};
