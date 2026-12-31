//! SELECT forms and SQL only PostgreSQL has; `crate::common` covers the rest.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::*;
use drizzle::core::expr::*;
use drizzle::postgres::prelude::*;

#[test]
fn an_aliased_cross_join_keeps_its_keyword() {
    tag!(JoinedSimple, "joined_simple");

    let SimpleSchema { simple } = SimpleSchema::new();
    let joined = Simple::alias::<JoinedSimple>();
    let sql = drizzle::postgres::builder::QueryBuilder::new::<SimpleSchema>()
        .select(simple.id)
        .from(simple)
        .cross_join(joined)
        .to_sql();

    assert_eq!(
        sql.sql(),
        r#"SELECT "simple"."id" FROM "simple" CROSS JOIN "simple" AS "joined_simple""#
    );
}

#[drizzle::test]
fn non_positive_pagination_is_sent_to_the_database(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([
            InsertSimple::new("alpha").with_id(1),
            InsertSimple::new("beta").with_id(2),
        ])
        .execute();

    // Bound, so the text and the cached statement are the same for each page.
    let none = db.select(simple.id).from(simple).limit(0);
    assert_eq!(
        none.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT $1"#
    );
    let ids: Vec<i32> = none.all();
    assert!(ids.is_empty());

    let from_start = db.select(simple.id).from(simple).offset(0);
    assert_eq!(
        from_start.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" OFFSET $1"#
    );
    let ids: Vec<i32> = from_start.all();
    assert_eq!(ids.len(), 2);

    let page = db
        .select(simple.id)
        .from(simple)
        .limit(Placeholder::named("limit"))
        .offset(Placeholder::named("offset"));
    assert_eq!(
        page.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT $1 OFFSET $2"#
    );

    // A negative value is written as a literal, and PostgreSQL rejects it.
    let negative_limit = db.select(simple.id).from(simple).limit(-1);
    assert_eq!(
        negative_limit.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT -1"#
    );
    let rows: Result<Vec<i32>, _> = result!(negative_limit.all());
    assert!(rows.is_err(), "LIMIT must not be negative");

    let negative_offset = db.select(simple.id).from(simple).offset(-1_i64);
    assert_eq!(
        negative_offset.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" OFFSET -1"#
    );
    let rows: Result<Vec<i32>, _> = result!(negative_offset.all());
    assert!(rows.is_err(), "OFFSET must not be negative");
}

#[drizzle::test]
fn derived_lateral_sql(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    tag!(LateralInner, "lateral_inner");

    tag!(LateralSimple, "lateral_simple");

    let lateral_inner = Simple::alias::<LateralInner>();
    let lateral = db
        .select((lateral_inner.id, lateral_inner.name))
        .from(lateral_inner)
        .r#where(eq(lateral_inner.id, simple.id))
        .alias(LateralSimple);
    let (lateral_id, lateral_name) = lateral.fields();

    let inner_lateral = db
        .select((simple.id, lateral_name))
        .from(simple)
        .inner_join_lateral((lateral.clone(), eq(simple.id, lateral_id)));
    assert_eq!(
        inner_lateral.to_sql().sql(),
        r#"SELECT "simple"."id", "lateral_simple"."name" FROM "simple" INNER JOIN LATERAL (SELECT "lateral_inner"."id", "lateral_inner"."name" FROM "simple" AS "lateral_inner" WHERE "lateral_inner"."id" = "simple"."id") AS "lateral_simple" ON "simple"."id" = "lateral_simple"."id""#
    );

    let cross_lateral = db
        .select((simple.id, lateral_name))
        .from(simple)
        .cross_join_lateral(lateral);
    assert_eq!(
        cross_lateral.to_sql().sql(),
        r#"SELECT "simple"."id", "lateral_simple"."name" FROM "simple" CROSS JOIN LATERAL (SELECT "lateral_inner"."id", "lateral_inner"."name" FROM "simple" AS "lateral_inner" WHERE "lateral_inner"."id" = "simple"."id") AS "lateral_simple""#
    );
}

#[drizzle::test]
fn casts_give_aggregates_and_enums_a_rust_type(db: &mut TestDb<TaskSchema>) {
    use drizzle::postgres::types::{Float8, Int4, Varchar};

    let TaskSchema { task, .. } = schema;
    db.insert(task)
        .values([
            InsertTask::new("a", Priority::High, PostStatus::Draft).with_id(1),
            InsertTask::new("b", Priority::High, PostStatus::Archived).with_id(2),
        ])
        .execute();

    let query = db
        .select((
            alias(cast(sum(task.id), Int4), "total"),
            cast(avg(task.id), Float8),
        ))
        .from(task);
    assert_eq!(
        query.to_sql().sql(),
        r#"SELECT CAST(SUM("task"."id") AS INTEGER) AS "total", CAST(AVG(CAST("task"."id" AS DOUBLE PRECISION)) AS DOUBLE PRECISION) FROM "task""#
    );
    let totals: (Option<i32>, Option<f64>) = query.get();
    assert_eq!(totals, (Some(3), Some(1.5)));

    let priorities: Vec<String> = db
        .select(distinct(cast(task.priority, Varchar)))
        .from(task)
        .all();
    assert_eq!(priorities, ["High"]);
}

#[cfg(feature = "chrono")]
#[drizzle::test]
fn the_current_date_and_time_decode_as_chrono_types(db: &mut TestDb<SimpleSchema>) {
    use chrono::{DateTime, NaiveDate, Utc};

    let SimpleSchema { simple } = schema;
    db.insert(simple).values([InsertSimple::new("a")]).execute();
    let row: Option<(NaiveDate, DateTime<Utc>)> = db
        .select((current_date(), current_timestamp()))
        .from(simple)
        .get();
    let (today, now) = row.expect("a row");
    assert!(chrono::Datelike::year(&today) >= 2024);
    assert!(now.timestamp() > 0);
}

#[drizzle::test]
fn queries_of_one_handle_nest(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(1),
            InsertSimple::new("b").with_id(2),
        ])
        .execute();
    let below: Vec<(i32, Option<i64>)> = db
        .select((simple.id, db.count(simple)))
        .from(simple)
        .r#where(lt(simple.id, db.count(simple)))
        .all();
    assert_eq!(below, [(1, Some(2))]);
}

#[drizzle::test]
fn get_of_several_rows_returns_the_first(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([InsertSimple::new("a"), InsertSimple::new("b")])
        .execute();
    let first: Option<SelectSimple> = db.select(()).from(simple).order_by(desc(simple.id)).get();
    assert_eq!(first.expect("a row").name, "b");
}

#[drizzle::test]
fn cached_statements_survive_a_column_type_change(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple).values([InsertSimple::new("a")]).execute();

    // Both paths cache the statement.
    let names: Vec<String> = db.select(simple.name).from(simple).all();
    assert_eq!(names, ["a"]);
    let prepared = db.select(simple.name).from(simple).prepare().into_owned();
    let prepared_names: Vec<String> = prepared.all(drizzle_client!(), []);
    assert_eq!(prepared_names, ["a"]);

    // The cached plans returned `text`; the column is now `varchar`, so
    // PostgreSQL rejects them ("cached plan must not change result type")
    // and drizzle prepares them again instead of failing from now on.
    result!(db.execute(SQL::raw(
        r#"ALTER TABLE "simple" ALTER COLUMN "name" TYPE varchar(20)"#
    )))?;

    let names: Vec<String> = db.select(simple.name).from(simple).all();
    assert_eq!(names, ["a"]);
    let prepared_names: Vec<String> = prepared.all(drizzle_client!(), []);
    assert_eq!(prepared_names, ["a"]);
}

#[drizzle::test]
fn distinct_on_names_the_columns_of_a_table(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(1),
            InsertSimple::new("a").with_id(2),
        ])
        .execute();
    let distinct = db
        .select_distinct_on(simple.name, simple)
        .from(simple)
        .order_by((asc(simple.name), desc(simple.id)));
    assert_eq!(
        distinct.to_sql().sql(),
        r#"SELECT DISTINCT ON ("simple"."name") "simple"."id", "simple"."name" FROM "simple" ORDER BY "simple"."name" ASC, "simple"."id" DESC"#
    );
    let rows: Vec<SelectSimple> = distinct.all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 2);
}

#[drizzle::test(postgres)]
fn distinct_on_is_ordered_by_a_column_it_does_not_select(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(1),
            InsertSimple::new("a").with_id(3),
            InsertSimple::new("b").with_id(2),
        ])
        .execute();
    let latest: Vec<(String,)> = db
        .select_distinct_on(simple.name, (simple.name,))
        .from(simple)
        .order_by((asc(simple.name), desc(simple.id)))
        .all();
    assert_eq!(latest, [("a".to_owned(),), ("b".to_owned(),)]);

    // A subquery decides which rows are the same.
    tag!(Same, "same");
    let same = Simple::alias::<Same>();
    let named = db
        .select(count(same.id))
        .from(same)
        .r#where(eq(same.name, simple.name));
    let distinct: Vec<(i32,)> = db
        .select_distinct_on(named, (simple.id,))
        .from(simple)
        .all();
    assert_eq!(distinct.len(), 2);
}
