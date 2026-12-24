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

#[derive(SQLiteFromRow, Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct UserResult {
    id: Uuid,
    age: Option<i64>,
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
fn json_storage(db: &mut TestDb<Schema>) {
    let Schema { jsonuser } = schema;

    let profile = Profile {
        age: 30,
        name: "John".to_string(),
        interests: vec!["Coding".to_string(), "Reading".to_string()],
    };

    let id = Uuid::new_v4();

    let stmt = db.insert(jsonuser).values([InsertJsonUser::new(
        id,
        "john@test.com",
        profile.clone(),
        serde_json::json!({ "enabled": true }),
    )]);

    // let stmt2 =
    //     db.insert(jsonuser)
    //         .values([InsertJsonUser::new(id, "john@test.com", jsonb(profile))]);

    stmt.execute();

    let stmt = db
        .select((
            jsonuser.id,
            cast(
                drizzle::sqlite::expr::json_extract(jsonuser.profile, "age"),
                drizzle::sqlite::types::Integer,
            )
            .alias("age"),
        ))
        .from(jsonuser)
        .r#where(eq(jsonuser.id, id));

    let user: UserResult = stmt.get().expect("a row");

    assert_eq!(user.id, id);
    assert_eq!(user.age, Some(30));

    // The table-generated row owns the custom JSON codec.
    let stmt = db.select(()).from(jsonuser).r#where(eq(jsonuser.id, id));

    let result: SelectJsonUser = stmt.get().expect("a row");

    assert_eq!(result.id, id);
    assert_eq!(result.email, "john@test.com");
    assert_eq!(result.profile, profile);
    assert_eq!(result.raw, serde_json::json!({ "enabled": true }));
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
    let borrowed = row();
    let owned = row().into_owned();

    let borrowed_values = borrowed.values();
    let owned_values = owned.values();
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

fn new_profile() -> Profile {
    Profile {
        name: "new".to_string(),
        ..Profile::default()
    }
}

#[SQLiteTable(NAME = "json_defaults", STRICT)]
struct JsonDefault {
    #[column(PRIMARY)]
    id: i64,
    #[column(JSON, DEFAULT_FN = new_profile)]
    profile: Profile,
    #[column(JSON, DEFAULT_FN = || Some(new_profile()))]
    backup: Option<Profile>,
    #[column(JSON, DEFAULT_FN = || None)]
    missing: Option<Profile>,
    #[column(DEFAULT_FN = || serde_json::json!([1]))]
    raw: serde_json::Value,
}

#[derive(SQLiteSchema)]
struct JsonDefaultSchema {
    rows: JsonDefault,
}

/// `DEFAULT_FN` on a JSON column returns the declared type, as elsewhere.
#[drizzle::test]
fn json_columns_take_application_defaults(db: &mut TestDb<JsonDefaultSchema>) {
    let JsonDefaultSchema { rows } = schema;
    db.insert(rows).value(InsertJsonDefault::new()).execute();

    let row: SelectJsonDefault = db.select(()).from(rows).get().expect("a row");
    assert_eq!(row.profile, new_profile());
    assert_eq!(row.backup, Some(new_profile()));
    assert_eq!(row.missing, None);
    assert_eq!(row.raw, serde_json::json!([1]));
}
