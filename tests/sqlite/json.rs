#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]
#![cfg(all(feature = "serde", feature = "uuid"))]

use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Profile {
    age: i64,
    name: String,
    interests: Vec<String>,
}

#[SQLiteTable(NAME = "json_users", STRICT)]
struct JsonUser {
    id: Uuid,
    email: String,
    #[column(JSON)]
    profile: Profile,
    raw: serde_json::Value,
}
#[derive(SQLiteSchema)]
struct Schema {
    jsonuser: JsonUser,
}

#[drizzle::test]
fn json_is_stored_as_text_that_sqlite_reads(db: &mut TestDb<Schema>) {
    use drizzle::sqlite::expr::json_extract;
    use drizzle::sqlite::types::{Integer, Text};

    let Schema { jsonuser } = schema;
    let profile = Profile {
        age: 30,
        name: "John".to_string(),
        interests: vec!["Coding".to_string(), "Reading".to_string()],
    };
    let id = Uuid::new_v4();
    let raw = serde_json::json!({ "enabled": true });
    db.insert(jsonuser)
        .value(InsertJsonUser::new(
            id,
            "john@test.com",
            profile.clone(),
            raw.clone(),
        ))
        .execute();

    let read: Option<(String, Option<i64>, Option<String>)> = db
        .select((
            r#typeof(jsonuser.profile),
            cast(json_extract(jsonuser.profile, "age"), Integer),
            cast(json_extract(jsonuser.profile, "name"), Text),
        ))
        .from(jsonuser)
        .r#where(eq(jsonuser.id, id))
        .get();
    assert_eq!(
        read,
        Some(("text".to_string(), Some(30), Some("John".to_string())))
    );
    let row: SelectJsonUser = db.select(()).from(jsonuser).get().expect("a row");
    assert_eq!((row.id, row.email.as_str()), (id, "john@test.com"));
    assert_eq!((row.profile, row.raw), (profile, raw));
}

#[drizzle::test]
fn owned_insert_model_keeps_json_values(db: &mut TestDb<Schema>) {
    use drizzle::core::SQLModel as _;

    let profile = Profile {
        age: 41,
        name: "Ada".to_string(),
        interests: vec!["Engines".to_string()],
    };

    // A JSON column inserts through `json(?)`; the owned model must keep that
    // expression and its value rather than replace them with a bound NULL.
    let id = Uuid::new_v4();
    let row = || {
        InsertJsonUser::new(
            id,
            "ada@test.com",
            profile.clone(),
            serde_json::json!({ "enabled": false }),
        )
    };
    let borrowed_values = row().values();
    let owned_values = row().into_owned().values();
    assert!(
        borrowed_values.sql().contains("json"),
        "{}",
        borrowed_values.sql()
    );
    assert_eq!(owned_values.sql(), borrowed_values.sql());
    assert!(
        owned_values.params().eq(borrowed_values.params()),
        "owned {:?} != borrowed {:?}",
        owned_values.params().collect::<Vec<_>>(),
        borrowed_values.params().collect::<Vec<_>>()
    );
}
