//! The relational query API (`db.query(table)`): load rows together with
//! their related rows, as nested structs, in one SQL statement.
//!
//! This module holds the driver-independent parts. Users reach them through
//! a driver's `db.query(...)`.
//!
//! [`QueryBuilder`] collects [`RelationHandle`]s via `.with()`. At execution
//! time, handles are rendered into SQL via [`RenderRelations`] and
//! [`build_query_sql`]. Results decode through [`DeserializeStore`] /
//! [`FromJsonObject`] and are assembled into concrete `*With*` row types by
//! [`BuildRow`].

mod builder;
mod deser;
#[doc(hidden)]
pub mod handle;
mod row;
mod sql;
mod store;

pub use builder::{
    AllColumns, BuildRow, BuildStore, Clauses, HasLimit, HasOffset, HasOrderBy, HasWhere,
    IntoColumnSelection, JsonColumnProjection, JsonProjectionKind, NoLimit, NoOrderBy, NoWhere,
    PartialColumns, QueryBuilder, QueryTable, ResolveSelect,
};
pub use deser::decode_postgres_bytea;
pub use deser::{
    DeserializeStore, FromJsonColumn, FromJsonField, FromJsonObject, JsonObjectDecoder, RawJson,
};
#[doc(hidden)]
pub use deser::{
    decode_bool, decode_column, decode_enum, decode_float, decode_json_text,
    decode_nullable_column, decode_text, deserialize_row,
};
pub use handle::RelationHandle;
pub use row::QueryRow;
pub use sql::{RelCardinality, RenderRelations, RenderedRelation, build_query_sql};
pub use store::RelEntry;
