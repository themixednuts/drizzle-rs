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
