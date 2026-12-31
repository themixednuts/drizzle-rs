#![cfg(all(
    any(feature = "rusqlite", feature = "turso", feature = "libsql"),
    feature = "uuid"
))]
//! UUIDs stored as TEXT and as BLOB, the default.

use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;
use uuid::Uuid;

#[SQLiteTable]
struct Uuids {
    #[column(PRIMARY)]
    id: i32,
    #[column(text, DEFAULT_FN = Uuid::new_v4)]
    text: Uuid,
    #[column(DEFAULT_FN = Uuid::new_v4)]
    blob: Uuid,
}

#[derive(SQLiteSchema)]
struct UuidSchema {
    uuids: Uuids,
}

#[drizzle::test]
fn inserts_and_updates_keep_the_storage_class(db: &mut TestDb<UuidSchema>) {
    let UuidSchema { uuids } = schema;
    macro_rules! assert_stored {
        ($id:literal, $text:expr, $blob:expr) => {{
            let classes: Option<(String, String)> = result!(
                db.select((r#typeof(uuids.text), r#typeof(uuids.blob)))
                    .from(uuids)
                    .r#where(and(eq(uuids.text, $text), eq(uuids.blob, $blob)))
                    .get()
            )?;
            assert_eq!(classes, Some(("text".to_string(), "blob".to_string())));
            let row: Option<SelectUuids> =
                result!(db.select(()).from(uuids).r#where(eq(uuids.id, $id)).get())?;
            let row = row.expect("a row");
            assert_eq!((row.text, row.blob), ($text, $blob));
        }};
    }
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    db.insert(uuids)
        .value(InsertUuids::new().with_id(1).with_text(a).with_blob(b))
        .execute();
    assert_stored!(1, a, b);
    db.update(uuids)
        .set(UpdateUuids::default().with_text(b).with_blob(a))
        .r#where(and(eq(uuids.text, a), eq(uuids.blob, b)))
        .execute();
    assert_stored!(1, b, a);

    db.insert(uuids)
        .value(InsertUuids::new().with_id(2))
        .execute();
    let generated: SelectUuids = db
        .select(())
        .from(uuids)
        .r#where(eq(uuids.id, 2))
        .get()
        .expect("a row");
    assert_ne!(generated.text, generated.blob);
    assert_stored!(2, generated.text, generated.blob);
}

/// A `Uuid` beside a `TEXT` column binds as text, on either side and through
/// `Option` and references; SQLite never finds a blob equal to a text.
#[drizzle::test]
fn a_text_column_compares_with_uuids(db: &mut TestDb<UuidSchema>) {
    let table = schema.uuids;
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    db.insert(table)
        .values([
            InsertUuids::new().with_id(1).with_text(a),
            InsertUuids::new().with_id(2).with_text(b),
        ])
        .execute();

    macro_rules! matching {
        ($condition:expr) => {
            db.select(table.id)
                .from(table)
                .r#where($condition)
                .order_by(table.id)
        };
    }
    let ids: Vec<i32> = matching!(eq(table.text, a)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(eq(table.text, &a)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(eq(table.text, a.to_string())).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(eq(table.text, Some(a))).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(eq(a, table.text)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(neq(table.text, a)).all();
    assert_eq!(ids, [2]);
    let ids: Vec<i32> = matching!(is_not_distinct_from(table.text, a)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(in_array(table.text, [a, b])).all();
    assert_eq!(ids, [1, 2]);
    let ids: Vec<i32> = matching!(not_in_array(table.text, [a])).all();
    assert_eq!(ids, [2]);
    let ids: Vec<i32> = matching!(between(table.text, a, a)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(between(a, table.text, table.text)).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(is_null(nullif(table.text, a))).all();
    assert_eq!(ids, [1]);
    let ids: Vec<i32> = matching!(eq(coalesce(nullif(table.text, b), a), a)).all();
    assert_eq!(ids, [1, 2]);

    let deleted = db.delete(table).r#where(neq(table.text, b)).execute();
    assert_eq!(deleted, 1);
}
