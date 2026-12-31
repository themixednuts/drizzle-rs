//! `PostgreSQL` schema objects (schemas, enums, sequences, roles, policies,
//! privileges, tables, columns, indexes, constraints, views) for migrations.
//!
//! Each object comes in two forms:
//!
//! - **`*Def` types** ([`TableDef`], [`ColumnDef`], ...) hold only `Copy`
//!   data (`&'static str`, `bool`, slices) so they can be built in `const`
//!   items. The schema macros generate these.
//! - **Runtime types** ([`Table`], [`Column`], ...) hold `Cow<'static, str>`
//!   and can be serialized with the `serde` feature. Migration snapshots
//!   store these, as a list of [`PostgresEntity`] values.
//!
//! Convert a definition with its `into_*` method or `From`. [`TableSQL`]
//! renders `CREATE TABLE` and related statements.
//!
//! Compared with `SQLite`, `PostgreSQL` adds schemas, enum types, sequences,
//! roles, row-level security policies, privileges, identity columns, and
//! index options such as operator classes and `NULLS FIRST`/`LAST`.
//!
//! # Examples
//!
//! ```
//! use drizzle_types::postgres::ddl::{ColumnDef, Table, TableDef};
//!
//! const USERS: TableDef = TableDef::new("public", "users");
//! const COLUMNS: &[ColumnDef] = &[
//!     ColumnDef::new("public", "users", "id", "integer").not_null(),
//!     ColumnDef::new("public", "users", "name", "text").default_value("'anonymous'"),
//! ];
//!
//! let table: Table = USERS.into_table();
//! assert_eq!(table.schema(), "public");
//! # let _ = COLUMNS;
//! ```

mod check_constraint;
mod column;
mod enum_type;
mod foreign_key;
mod index;
mod policy;
mod primary_key;
mod privilege;
mod role;
mod schema;
mod sequence;
pub mod sql;
mod unique_constraint;
mod view;

// Const-friendly definition types
pub use check_constraint::CheckConstraintDef;
pub use column::{ColumnDef, GeneratedDef, GeneratedType, IdentityDef, IdentityType};
pub use enum_type::EnumDef;
pub use foreign_key::{ForeignKeyDef, ReferentialAction};
pub use index::{IndexColumn, IndexColumnDef, IndexDef, OpclassDef};
pub use policy::PolicyDef;
pub use primary_key::PrimaryKeyDef;
pub use privilege::{PrivilegeDef, PrivilegeType};
pub use role::RoleDef;
pub use schema::SchemaDef;
pub use sequence::SequenceDef;
pub use unique_constraint::UniqueConstraintDef;
pub use view::{StorageFloat, ViewDef, ViewWithOptionDef};

// Runtime types for serde
pub use check_constraint::CheckConstraint;
pub use column::{Column, Generated, Identity};
pub use enum_type::Enum;
pub use foreign_key::ForeignKey;
pub use index::{Index, KeyColumn, Opclass, split_collation};
pub use policy::Policy;
pub use primary_key::PrimaryKey;
pub use privilege::Privilege;
pub use role::Role;
pub use schema::Schema;
pub use sequence::Sequence;
pub use unique_constraint::UniqueConstraint;
pub use view::{View, ViewWithOption};

// SQL generation
pub use sql::TableSQL;

#[cfg(feature = "serde")]
pub use crate::serde_helpers::{
    cow_from_string, cow_option_from_string, cow_option_vec_from_strings, cow_vec_from_strings,
};

/// `entityType` of schemas
pub const ENTITY_TYPE_SCHEMAS: &str = "schemas";
/// `entityType` of enums
pub const ENTITY_TYPE_ENUMS: &str = "enums";
/// `entityType` of sequences
pub const ENTITY_TYPE_SEQUENCES: &str = "sequences";
/// `entityType` of roles
pub const ENTITY_TYPE_ROLES: &str = "roles";
/// `entityType` of policies
pub const ENTITY_TYPE_POLICIES: &str = "policies";
/// `entityType` of tables
pub const ENTITY_TYPE_TABLES: &str = "tables";
/// `entityType` of columns
pub const ENTITY_TYPE_COLUMNS: &str = "columns";
/// `entityType` of indexes
pub const ENTITY_TYPE_INDEXES: &str = "indexes";
/// `entityType` of foreign keys
pub const ENTITY_TYPE_FKS: &str = "fks";
/// `entityType` of primary keys
pub const ENTITY_TYPE_PKS: &str = "pks";
/// `entityType` of unique constraints
pub const ENTITY_TYPE_UNIQUES: &str = "uniques";
/// `entityType` of check constraints
pub const ENTITY_TYPE_CHECKS: &str = "checks";
/// `entityType` of views
pub const ENTITY_TYPE_VIEWS: &str = "views";
/// `entityType` of privileges
pub const ENTITY_TYPE_PRIVILEGES: &str = "privileges";

mod table;

pub use table::{Table, TableDef};

/// Any `PostgreSQL` schema object: one element of a snapshot's `ddl` array.
///
/// With `serde`, the variant is stored in an `entityType` field, using the
/// `ENTITY_TYPE_*` names (`"tables"`, `"columns"`, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "entityType"))]
pub enum PostgresEntity {
    #[cfg_attr(feature = "serde", serde(rename = "schemas"))]
    Schema(Schema),
    #[cfg_attr(feature = "serde", serde(rename = "enums"))]
    Enum(Enum),
    #[cfg_attr(feature = "serde", serde(rename = "sequences"))]
    Sequence(Sequence),
    #[cfg_attr(feature = "serde", serde(rename = "roles"))]
    Role(Role),
    #[cfg_attr(feature = "serde", serde(rename = "policies"))]
    Policy(Policy),
    #[cfg_attr(feature = "serde", serde(rename = "privileges"))]
    Privilege(Privilege),
    #[cfg_attr(feature = "serde", serde(rename = "tables"))]
    Table(Table),
    #[cfg_attr(feature = "serde", serde(rename = "columns"))]
    Column(Column),
    #[cfg_attr(feature = "serde", serde(rename = "indexes"))]
    Index(Index),
    #[cfg_attr(feature = "serde", serde(rename = "fks"))]
    ForeignKey(ForeignKey),
    #[cfg_attr(feature = "serde", serde(rename = "pks"))]
    PrimaryKey(PrimaryKey),
    #[cfg_attr(feature = "serde", serde(rename = "uniques"))]
    UniqueConstraint(UniqueConstraint),
    #[cfg_attr(feature = "serde", serde(rename = "checks"))]
    CheckConstraint(CheckConstraint),
    #[cfg_attr(feature = "serde", serde(rename = "views"))]
    View(View),
}
