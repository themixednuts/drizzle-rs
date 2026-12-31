#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct User {
    #[column(PRIMARY)]
    id: i32,
    email: String,
    username: String,
}

#[SQLiteIndex(unique)]
struct UserEmailUsernameIdx(User::email, User::username);

#[SQLiteIndex]
struct UserIdx(User::id);

#[SQLiteIndex(unique, where = "username <> ''")]
struct ActiveUserIdx(User::username);

#[test]
fn indexes_render_their_options() {
    assert_eq!(
        UserIdx::new().to_sql().sql(),
        r#"CREATE INDEX "user_idx" ON "user" ("id");"#
    );
    assert_eq!(
        UserEmailUsernameIdx::new().to_sql().sql(),
        r#"CREATE UNIQUE INDEX "user_email_username_idx" ON "user" ("email", "username");"#
    );
    let partial = ActiveUserIdx::new().to_sql().sql();
    assert_eq!(partial, ActiveUserIdx::ddl_sql());
    assert_eq!(
        partial,
        r#"CREATE UNIQUE INDEX "active_user_idx" ON "user" ("username") WHERE username <> '';"#
    );
}
