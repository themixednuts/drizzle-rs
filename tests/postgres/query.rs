#![cfg(all(
    any(feature = "postgres-sync", feature = "tokio-postgres"),
    feature = "query",
    feature = "uuid"
))]

//! Relational Query API on PostgreSQL.
//!
//! The portable scenarios live in `crate::common::relational`; this file keeps
//! schema qualification, rows too wide for one JSON object, and `bytea`.

use drizzle::core::asc;
use drizzle::core::expr::eq;
use drizzle::postgres::prelude::*;
use uuid::Uuid;

crate::common::query::shared_relational_query_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    drizzle::postgres::types::Int4,
    drizzle_postgres::common::PostgresTransactionType::default()
);
crate::common::query::shared_view_query_suite!(
    postgres,
    PostgresTable,
    PostgresView,
    PostgresSchema
);
crate::common::relational::shared_relational_api_suite!(
    postgres,
    PostgresTable,
    PostgresView,
    PostgresSchema,
    drizzle::postgres::types::Int4,
    drizzle_postgres::common::PostgresTransactionType::default()
);

crate::common::query::shared_relation_key_suite!(postgres, PostgresTable, PostgresSchema);

#[PostgresTable(TEMPORARY, NAME = "query_temp_metadata")]
struct QueryTempMetadata {
    #[column(PRIMARY)]
    id: i32,
}

#[PostgresTable(SCHEMA = "tenant", NAME = "query_tenant_metadata")]
struct QueryTenantMetadata {
    #[column(PRIMARY)]
    id: i32,
}

/// The name of `T` in a statement.
fn name_of<T: drizzle::core::query::QueryTable>() -> String {
    SQL::<PostgresValue>::table(T::TABLE).sql()
}

#[test]
fn query_table_metadata_only_qualifies_explicit_postgres_schemas() {
    assert_eq!(name_of::<QueryTempMetadata>(), r#""query_temp_metadata""#);
    assert_eq!(
        name_of::<QueryTenantMetadata>(),
        r#""tenant"."query_tenant_metadata""#
    );
}

#[PostgresView(DEFINITION = "SELECT id, title, author_id FROM post")]
struct PostView {
    id: Uuid,
    title: String,
    author_id: Option<Uuid>,
}

#[PostgresView(EXISTING, NAME = "qualified_post_view", SCHEMA = "analytics")]
struct QualifiedPostView {
    id: Uuid,
    title: String,
    author_id: Option<Uuid>,
}

#[test]
fn query_view_schema_metadata_only_qualifies_explicit_schemas() {
    assert_eq!(name_of::<PostView>(), r#""post_view""#);
    assert_eq!(
        name_of::<QualifiedPostView>(),
        r#""analytics"."qualified_post_view""#
    );
}

#[PostgresTable(NAME = "query_wide_parents")]
struct WideParent {
    #[column(PRIMARY)]
    id: i32,
}

/// More columns than one `json_build_object` call takes (100 arguments, so
/// 50 key-value pairs).
#[PostgresTable(NAME = "query_wide_children")]
struct WideChild {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = WideParent::id)]
    wide_parent_id: i32,
    c1: Option<i32>,
    c2: Option<i32>,
    c3: Option<i32>,
    c4: Option<i32>,
    c5: Option<i32>,
    c6: Option<i32>,
    c7: Option<i32>,
    c8: Option<i32>,
    c9: Option<i32>,
    c10: Option<i32>,
    c11: Option<i32>,
    c12: Option<i32>,
    c13: Option<i32>,
    c14: Option<i32>,
    c15: Option<i32>,
    c16: Option<i32>,
    c17: Option<i32>,
    c18: Option<i32>,
    c19: Option<i32>,
    c20: Option<i32>,
    c21: Option<i32>,
    c22: Option<i32>,
    c23: Option<i32>,
    c24: Option<i32>,
    c25: Option<i32>,
    c26: Option<i32>,
    c27: Option<i32>,
    c28: Option<i32>,
    c29: Option<i32>,
    c30: Option<i32>,
    c31: Option<i32>,
    c32: Option<i32>,
    c33: Option<i32>,
    c34: Option<i32>,
    c35: Option<i32>,
    c36: Option<i32>,
    c37: Option<i32>,
    c38: Option<i32>,
    c39: Option<i32>,
    c40: Option<i32>,
    c41: Option<i32>,
    c42: Option<i32>,
    c43: Option<i32>,
    c44: Option<i32>,
    c45: Option<i32>,
    c46: Option<i32>,
    c47: Option<i32>,
    c48: Option<i32>,
    c49: Option<i32>,
    c50: Option<i32>,
    c51: Option<i32>,
    c52: Option<i32>,
    c53: Option<i32>,
    c54: Option<i32>,
    c55: Option<i32>,
}

#[derive(PostgresSchema)]
struct WideSchema {
    wide_parent: WideParent,
    wide_child: WideChild,
}

#[drizzle::test]
fn relations_load_rows_wider_than_one_json_object_call(db: &mut TestDb<WideSchema>) {
    let WideSchema {
        wide_parent,
        wide_child,
    } = schema;
    db.insert(wide_parent)
        .values([InsertWideParent::new(1)])
        .execute();
    db.insert(wide_child)
        .values([InsertWideChild::new(10, 1)
            .with_c1(1)
            .with_c50(50)
            .with_c55(55)])
        .execute();

    let parents = db
        .query(wide_parent)
        .with(wide_parent.wide_children())
        .find_many();
    assert_eq!(parents.len(), 1);
    let child = &parents[0].wide_children[0];
    assert_eq!(
        (child.id, child.c1, child.c50, child.c51, child.c55),
        (10, Some(1), Some(50), None, Some(55))
    );
}

#[PostgresTable(NAME = "bytea_owners")]
struct ByteaOwner {
    #[column(PRIMARY)]
    id: i32,
}

#[PostgresTable(NAME = "bytea_files")]
struct ByteaFile {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = ByteaOwner::id)]
    owner_id: i32,
    data: Vec<u8>,
    digest: [u8; 4],
    thumbnail: Option<Vec<u8>>,
}

#[derive(PostgresSchema)]
struct ByteaSchema {
    owner: ByteaOwner,
    file: ByteaFile,
}

/// `json_build_object` renders `bytea` as hex text (`"\\x0102"`); a
/// relation with a `bytea` column still decodes into bytes.
#[drizzle::test]
fn relations_decode_bytea_columns(db: &mut TestDb<ByteaSchema>) {
    let ByteaSchema { owner, file } = schema;
    db.insert(owner)
        .values([InsertByteaOwner::new(1)])
        .execute();
    db.insert(file)
        .values([
            InsertByteaFile::new(10, 1, vec![0x00, 0xab, 0xff], [1, 2, 3, 4])
                .with_thumbnail(vec![7]),
        ])
        .execute();
    db.insert(file)
        .values([InsertByteaFile::new(11, 1, Vec::new(), [0; 4])])
        .execute();

    let owners = db
        .query(owner)
        .with(owner.bytea_files().order_by(asc(file.id)))
        .find_many();
    let files = &owners[0].bytea_files;
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].data, [0x00, 0xab, 0xff]);
    assert_eq!(files[0].digest, [1, 2, 3, 4]);
    assert_eq!(files[0].thumbnail, Some(vec![7]));
    assert_eq!(files[1].data, Vec::<u8>::new());
    assert_eq!(files[1].thumbnail, None);
}
