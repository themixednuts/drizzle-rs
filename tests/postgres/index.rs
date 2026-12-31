#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use drizzle::postgres::prelude::*;

#[PostgresTable]
struct UniqueConstraintAccount {
    #[column(primary, serial)]
    id: i32,
    #[column(unique, name = "email_address")]
    email: String,
}

#[derive(PostgresSchema)]
struct UniqueConstraintSchema {
    accounts: UniqueConstraintAccount,
}

#[test]
fn unique_column_is_a_named_constraint_target() {
    let db = drizzle::postgres::builder::QueryBuilder::new::<UniqueConstraintSchema>();
    let accounts = UniqueConstraintSchema::new().accounts;

    let statement = db
        .insert(accounts)
        .values([InsertUniqueConstraintAccount::new("active@example.com")])
        .on_conflict_on_constraint(accounts.email)
        .do_nothing()
        .to_sql();

    assert_eq!(
        statement.sql(),
        r#"INSERT INTO "unique_constraint_account" ("email_address") VALUES ($1) ON CONFLICT ON CONSTRAINT "unique_constraint_account_email_address_key" DO NOTHING"#
    );
}

#[PostgresTable(name = "odd\"names", schema = "in\"side")]
struct OddNames {
    #[column(primary, name = "i\"d")]
    id: i32,
}

#[PostgresIndex(name = "by\"id", unique, concurrent, method = "btree", where = "true")]
struct OddNamesIdx(OddNames::id);

#[test]
fn index_ddl_places_every_option_and_quotes_names() {
    assert_eq!(
        OddNamesIdx::ddl_sql(),
        r#"CREATE UNIQUE INDEX CONCURRENTLY "by""id" ON "in""side"."odd""names" USING btree ("i""d") WHERE true;"#
    );
}

#[PostgresTable(name = "chi\"ld")]
struct OddChild {
    #[column(primary, references = OddNames::id)]
    id: i32,
}

#[PostgresView(
    name = "odd\"view",
    query(
        select(OddNames::id),
        from(OddNames),
        filter(not(is_null(OddNames::id)))
    )
)]
struct OddView {
    #[column(name = "a\"s")]
    id: i32,
}

#[test]
fn names_from_other_macros_are_quoted() {
    let sql = OddChild::ddl_sql();
    assert!(
        sql.contains(r#"REFERENCES "in""side"."odd""names"("i""d")"#),
        "{sql}"
    );
    assert_eq!(
        OddView::ddl_sql(),
        r#"CREATE VIEW "odd""view" AS SELECT "in""side"."odd""names"."i""d" AS "a""s" FROM "in""side"."odd""names" WHERE NOT ("in""side"."odd""names"."i""d" IS NULL);"#
    );
}

#[PostgresTable(name = "index_members")]
struct Member {
    #[column(primary)]
    id: i32,
    email: String,
    joined: Option<i64>,
}

#[PostgresIndex(unique)]
struct MemberEmailIdx(#[index(expr = "lower(email)", desc)] Member::email);

#[PostgresIndex]
struct MemberSearchIdx(
    #[index(opclass = "text_pattern_ops", nulls_first)] Member::email,
    #[index(desc, nulls_last)] Member::joined,
    #[index(desc)] Member::id,
);

#[PostgresIndex(unique)]
struct MemberCollatedIdx(
    #[index(collate = "C")] Member::email,
    #[index(expr = "email || 'x'", collate = "POSIX", desc)] Member::email,
);

#[derive(PostgresSchema)]
struct MemberSchema {
    members: Member,
    member_email_idx: MemberEmailIdx,
    member_search_idx: MemberSearchIdx,
    member_collated_idx: MemberCollatedIdx,
}

#[test]
fn the_columns_of_an_index_have_options() {
    assert_eq!(
        MemberEmailIdx::ddl_sql(),
        r#"CREATE UNIQUE INDEX "member_email_idx" ON "index_members" ((lower(email)) DESC);"#
    );
    assert_eq!(
        MemberSearchIdx::ddl_sql(),
        r#"CREATE INDEX "member_search_idx" ON "index_members" ("email" text_pattern_ops NULLS FIRST, "joined" DESC NULLS LAST, "id" DESC);"#
    );
    assert_eq!(
        MemberCollatedIdx::ddl_sql(),
        r#"CREATE UNIQUE INDEX "member_collated_idx" ON "index_members" ("email" COLLATE "C", (email || 'x') COLLATE "POSIX" DESC);"#
    );
}

#[drizzle::test]
fn an_index_on_an_expression_is_a_conflict_target(db: &mut TestDb<MemberSchema>) {
    let MemberSchema {
        members,
        member_email_idx,
        member_collated_idx,
        ..
    } = schema;
    for (id, email) in [(1, "ada@example.com"), (2, "ADA@example.com")] {
        db.insert(members)
            .value(InsertMember::new(id, email))
            .on_conflict(member_email_idx)
            .do_update(UpdateMember::default().with_joined(2))
            .execute();
    }
    let rows: Vec<(i32, Option<i64>)> = db.select((members.id, members.joined)).from(members).all();
    assert_eq!(rows, [(1, Some(2))]);

    db.insert(members)
        .value(InsertMember::new(3, "ada@example.com"))
        .on_conflict(member_collated_idx)
        .do_update(UpdateMember::default().with_joined(3))
        .execute();
    let rows: Vec<(i32, Option<i64>)> = db.select((members.id, members.joined)).from(members).all();
    assert_eq!(rows, [(1, Some(3))]);
}
