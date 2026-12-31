//! Array operators and arrays with NULL elements.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use drizzle::core::expr::eq;
use drizzle::postgres::expr::{PgArray, array_contained, array_contains, array_overlaps};
use drizzle::postgres::prelude::*;

#[PostgresTable(NAME = "pg_array_ops_posts")]
struct ArrayPost {
    #[column(serial, primary)]
    id: i32,
    tags: Vec<String>,
    scores: Vec<i32>,
}

#[derive(PostgresSchema)]
struct ArrayPostSchema {
    posts: ArrayPost,
}

#[drizzle::test]
fn array_operators_match_rows(db: &mut TestDb<ArrayPostSchema>) {
    use drizzle::postgres::expr::ArrayExprExt;

    let ArrayPostSchema { posts } = schema;
    db.insert(posts)
        .values([
            InsertArrayPost::new(vec!["rust".to_string(), "sql".to_string()], vec![1, 2, 3]),
            InsertArrayPost::new(vec!["python".to_string()], vec![4]),
        ])
        .execute();

    macro_rules! matches {
        ($operator:literal, $condition:expr) => {{
            let query = db
                .select(posts.id)
                .from(posts)
                .r#where($condition)
                .order_by(posts.id);
            assert!(query.to_sql().sql().contains($operator));
            let ids: Vec<i32> = result!(query.all())?;
            ids
        }};
    }
    assert_eq!(
        matches!("@>", array_contains(posts.tags, PgArray(vec!["rust"]))),
        [1]
    );
    assert_eq!(
        matches!(
            "<@",
            array_contained(posts.scores, PgArray(vec![1, 2, 3, 4]))
        ),
        [1, 2]
    );
    assert_eq!(
        matches!(
            "&&",
            array_overlaps(posts.tags, PgArray(vec!["python", "go"]))
        ),
        [2]
    );
    assert_eq!(
        matches!("@>", posts.tags.array_contains(PgArray(vec!["sql"]))),
        [1]
    );
    assert_eq!(
        matches!("<@", posts.scores.array_contained(PgArray(vec![4, 5]))),
        [2]
    );
    assert_eq!(
        matches!("&&", posts.tags.array_overlaps(posts.tags)),
        [1, 2]
    );
}

/// Arrays whose elements may be NULL: `Vec<Option<T>>` is a nullable-element
/// native array, and `None` elements are SQL NULL elements.
#[PostgresTable(NAME = "pg_nullable_element_arrays")]
struct NullableElementArray {
    #[column(serial, primary)]
    id: i32,
    scores: Vec<Option<i32>>,
    tags: Option<Vec<Option<String>>>,
}

#[derive(PostgresSchema)]
struct NullableElementArraySchema {
    posts: ArrayPost,
    arrays: NullableElementArray,
}

#[drizzle::test]
fn nullable_element_arrays_round_trip(db: &mut TestDb<NullableElementArraySchema>) {
    let NullableElementArraySchema { posts, arrays } = schema;
    db.insert(arrays)
        .values([
            InsertNullableElementArray::new(vec![Some(1), None, Some(3)])
                .with_tags(vec![Some("a".to_string()), None]),
        ])
        .execute();

    let row: SelectNullableElementArray = db.select(()).from(arrays).get().expect("a row");
    assert_eq!(row.scores, vec![Some(1), None, Some(3)]);
    assert_eq!(row.tags, Some(vec![Some("a".to_string()), None]));

    // NULL elements are SQL NULL, not a placeholder value.
    let nulls: Vec<(bool, bool)> = db.all(SQL::raw(
        r#"SELECT "scores"[2] IS NULL, "tags"[2] IS NULL FROM "pg_nullable_element_arrays""#,
    ));
    assert_eq!(nulls, [(true, true)]);

    // An array without NULLs is also one that may have them.
    db.insert(posts)
        .values([InsertArrayPost::new(vec!["python".to_string()], vec![4])])
        .execute();
    db.insert(arrays)
        .columns(arrays.scores)
        .select(db.select(posts.scores).from(posts))
        .execute();
    let copied: Vec<Vec<Option<i32>>> = db
        .select(arrays.scores)
        .from(arrays)
        .r#where(eq(arrays.id, 2))
        .all();
    assert_eq!(copied, [[Some(4)]]);
    db.delete(arrays).r#where(eq(arrays.id, 2)).execute();

    db.update(arrays)
        .set(UpdateNullableElementArray::default().with_scores(vec![None]))
        .r#where(true)
        .execute();
    let row: SelectNullableElementArray = db.select(()).from(arrays).get().expect("a row");
    assert_eq!(row.scores, vec![None]);
    assert_eq!(row.tags, Some(vec![Some("a".to_string()), None]));
}

/// A `json`/`jsonb` column of `Vec<Option<T>>` is one JSON document: `None`
/// elements are JSON `null`, and a `None` column is SQL NULL.
#[cfg(feature = "serde")]
#[PostgresTable(NAME = "pg_nullable_element_json_arrays")]
struct NullableElementJsonArray {
    #[column(serial, primary)]
    id: i32,
    #[column(json)]
    scores: Vec<Option<i32>>,
    #[column(jsonb)]
    tags: Option<Vec<Option<String>>>,
}

#[cfg(feature = "serde")]
#[derive(PostgresSchema)]
struct NullableElementJsonArraySchema {
    arrays: NullableElementJsonArray,
}

#[cfg(feature = "serde")]
#[drizzle::test]
fn nullable_element_json_arrays_round_trip(db: &mut TestDb<NullableElementJsonArraySchema>) {
    let NullableElementJsonArraySchema { arrays } = schema;
    db.insert(arrays)
        .values([InsertNullableElementJsonArray::new(vec![Some(1), None])])
        .execute();

    let row: SelectNullableElementJsonArray = db.select(()).from(arrays).get().expect("a row");
    assert_eq!(row.scores, vec![Some(1), None]);
    assert_eq!(row.tags, None);

    let shape: Vec<(String, bool)> = db.all(SQL::raw(
        r#"SELECT "scores"::text, "tags" IS NULL FROM "pg_nullable_element_json_arrays""#,
    ));
    assert_eq!(shape, [("[1,null]".to_string(), true)]);
}
