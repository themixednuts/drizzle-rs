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

#[SQLiteTable(NAME = "odd \"index\" table")]
struct Member {
    #[column(PRIMARY)]
    id: i32,
    #[column(name = "e\"mail")]
    email: String,
    joined: i64,
}

#[SQLiteIndex(unique)]
struct MemberEmailIdx(#[index(collate = NOCASE, desc)] Member::email);

#[SQLiteIndex]
struct MemberSearchIdx(
    #[index(expr = "length(id) + joined", desc)] Member::id,
    #[index(asc)] Member::joined,
    #[index(expr = "joined || 'A'", collate = NOCASE)] Member::joined,
);

#[derive(SQLiteSchema)]
struct MemberSchema {
    members: Member,
    member_email_idx: MemberEmailIdx,
    member_search_idx: MemberSearchIdx,
}

#[test]
fn the_columns_of_an_index_have_options() {
    assert_eq!(
        MemberEmailIdx::ddl_sql(),
        r#"CREATE UNIQUE INDEX "member_email_idx" ON "odd ""index"" table" ("e""mail" COLLATE NOCASE DESC);"#
    );
    assert_eq!(
        MemberSearchIdx::ddl_sql(),
        r#"CREATE INDEX "member_search_idx" ON "odd ""index"" table" (length(id) + joined DESC, "joined", (joined || 'A') COLLATE NOCASE);"#
    );
}

#[drizzle::test]
fn an_index_with_a_collation_is_a_conflict_target(db: &mut TestDb<MemberSchema>) {
    let MemberSchema {
        members,
        member_email_idx,
        ..
    } = schema;
    for email in ["ada@example.com", "ADA@example.com"] {
        db.insert(members)
            .value(InsertMember::new(email, 1))
            .on_conflict(member_email_idx)
            .do_update(UpdateMember::default().with_joined(2))
            .execute();
    }
    let rows: Vec<(String, i64)> = db
        .select((members.email, members.joined))
        .from(members)
        .all();
    assert_eq!(rows, [("ada@example.com".to_owned(), 2)]);
}
