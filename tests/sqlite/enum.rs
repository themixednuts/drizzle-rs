#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;

#[derive(SQLiteEnum, PartialEq, Clone, Default, Debug)]
pub enum UserRole {
    #[default]
    Guest,
    Member,
    Admin,
}

#[derive(SQLiteEnum, Default, Debug, Clone, PartialEq)]
pub enum AccountStatus {
    Suspended = -1,
    #[default]
    Inactive = 3,
    Active,
}

#[derive(SQLiteEnum, Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
enum SharedJobStatus {
    #[default]
    Queued = 0,
    Complete = 1,
}

#[SQLiteTable]
struct UserAccount {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i64,
    name: String,
    #[column(ENUM)]
    role: UserRole,
    #[column(integer, ENUM)]
    status: AccountStatus,
}

#[SQLiteTable]
struct PrimaryJob {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i64,
    status: SharedJobStatus,
}

#[SQLiteTable]
struct SecondaryJob {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i64,
    status: SharedJobStatus,
}

#[SQLiteTable]
struct NullableJob {
    #[column(PRIMARY, AUTOINCREMENT)]
    id: i64,
    #[column(integer, ENUM)]
    status: Option<SharedJobStatus>,
}

#[derive(SQLiteSchema)]
pub struct Schema {
    user_account: UserAccount,
    primary_job: PrimaryJob,
    secondary_job: SecondaryJob,
    nullable_job: NullableJob,
}

#[test]
fn names_parse_and_other_storage_is_rejected() {
    assert_eq!(UserRole::Admin.to_string(), "Admin");
    assert_eq!(AccountStatus::Active.to_string(), "Active");
    assert_eq!("Member".parse::<UserRole>().unwrap(), UserRole::Member);
    assert_eq!(
        "Suspended".parse::<AccountStatus>().unwrap(),
        AccountStatus::Suspended
    );
    assert!(SharedJobStatus::decode(SQLiteValueRef::Text("Complete")).is_err());
    assert!(UserRole::decode(SQLiteValueRef::Integer(0)).is_err());
}

#[cfg(feature = "query")]
#[test]
fn enum_query_codec_rejects_wrong_storage_class() {
    let integer_as_text = drizzle::core::serde_json::json!({
        "$drizzle_storage": "text",
        "$drizzle_value": "Complete",
    });
    let text_as_integer = drizzle::core::serde_json::json!({
        "$drizzle_storage": "integer",
        "$drizzle_value": 0,
    });

    assert!(SharedJobStatus::decode_json(&integer_as_text).is_err());
    assert!(UserRole::decode_json(&text_as_integer).is_err());
}

#[test]
fn repr_enum_without_column_marker_uses_integer_ddl_in_multiple_tables() {
    assert!(
        PrimaryJob::ddl_sql().contains("`status` INTEGER NOT NULL"),
        "primary table must use the enum's INTEGER storage authority"
    );
    assert!(
        SecondaryJob::ddl_sql().contains("`status` INTEGER NOT NULL"),
        "secondary table must use the same enum's INTEGER storage authority"
    );
    assert_eq!(
        <PrimaryJob as drizzle::core::DrizzleTable>::TABLE_REF.columns[1].sql_type,
        "INTEGER"
    );
}

#[cfg(feature = "rusqlite")]
#[test]
fn repr_enum_rusqlite_parameter_binds_as_integer() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE jobs (status INTEGER NOT NULL) STRICT")
        .unwrap();
    connection
        .execute(
            "INSERT INTO jobs (status) VALUES (?1)",
            rusqlite::params![SharedJobStatus::Complete],
        )
        .unwrap();
    let storage_class: String = connection
        .query_row("SELECT typeof(status) FROM jobs", [], |row| row.get(0))
        .unwrap();

    assert_eq!(storage_class, "integer");
    assert!(
        connection
            .query_row("SELECT 'Complete'", [], |row| {
                row.get::<_, SharedJobStatus>(0)
            })
            .is_err()
    );
}

#[drizzle::test]
fn columns_store_the_name_or_the_discriminant(db: &mut TestDb<Schema>) {
    let Schema {
        user_account,
        secondary_job,
        ..
    } = schema;
    db.insert(user_account)
        .value(InsertUserAccount::new(
            "Ada",
            UserRole::Member,
            AccountStatus::Suspended,
        ))
        .execute();
    let stored: Vec<(String, String, String, i64)> = db
        .select((
            typeof_(user_account.role),
            cast(user_account.role, drizzle::sqlite::types::Text),
            typeof_(user_account.status),
            cast(user_account.status, drizzle::sqlite::types::Integer),
        ))
        .from(user_account)
        .all();
    let [(role_type, role, status_type, status)] = stored.as_slice() else {
        panic!("one row, got {stored:?}");
    };
    assert_eq!((role_type.as_str(), role.as_str()), ("text", "Member"));
    assert_eq!((status_type.as_str(), *status), ("integer", -1));
    let account: Option<SelectUserAccount> = db.select(()).from(user_account).get();
    assert_eq!(
        account.expect("a row").status,
        AccountStatus::Suspended,
        "a negative discriminant"
    );

    // Without `column(ENUM)`, the enum's own storage decides.
    db.insert(secondary_job)
        .values([
            InsertSecondaryJob::new(SharedJobStatus::Queued),
            InsertSecondaryJob::new(SharedJobStatus::Complete),
        ])
        .execute();
    let complete: Vec<SelectSecondaryJob> = db
        .select(())
        .from(secondary_job)
        .r#where(eq(secondary_job.status, SharedJobStatus::Complete))
        .all();
    assert_eq!(complete.len(), 1);
    assert_eq!(complete[0].status, SharedJobStatus::Complete);
    #[cfg(feature = "query")]
    {
        let rows = db.query(secondary_job).find_many();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].status, SharedJobStatus::Complete);
    }
}

#[drizzle::test]
fn an_unknown_stored_value_is_an_error(db: &mut TestDb<Schema>) {
    let Schema { nullable_job, .. } = schema;
    db.insert(nullable_job)
        .value(InsertNullableJob::new())
        .execute();
    let row: Option<SelectNullableJob> = db.select(()).from(nullable_job).get();
    assert_eq!(row.expect("a row").status, None);

    db.execute(SQL::raw("UPDATE nullable_job SET status = 99"));
    let rows: drizzle::Result<Vec<SelectNullableJob>> =
        result!(db.select(()).from(nullable_job).all());
    let error = rows.expect_err("99 is not a variant").to_string();
    assert!(error.contains("99"), "{error}");
}
