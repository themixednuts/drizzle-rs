#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]
use drizzle::core::expr::*;
use drizzle::{sql, sqlite::prelude::*};

use crate::common::schema::sqlite::{InsertSimple, SelectSimple, Simple, SimpleSchema};

#[drizzle::test]
fn columns_are_reached_through_the_schema_or_the_type(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let expected =
        r#"SELECT "simple"."id", "simple"."name" FROM "simple" WHERE "simple"."name" = ?"#;
    for sql in [
        db.select(())
            .from(simple)
            .r#where(eq(Simple::name, "a"))
            .to_sql(),
        db.select((simple.id, simple.name))
            .from(simple)
            .r#where(eq(simple.name, "a"))
            .to_sql(),
    ] {
        assert_eq!(sql.sql(), expected);
        assert_eq!(sql.params().collect::<Vec<_>>(), [&SQLiteValue::from("a")]);
    }
}

#[drizzle::test]
fn sql_templates_take_names_and_arguments(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let id = 4;
    db.insert(simple)
        .values([
            InsertSimple::new("a").with_id(id),
            InsertSimple::new("b").with_id(5),
        ])
        .execute();
    for query in [
        sql!("SELECT * FROM {simple} WHERE {simple.id} = {id}"),
        sql!("SELECT * FROM {} WHERE {} = {}", simple, simple.id, id),
        sql!("SELECT * FROM {} WHERE {simple.id} = {}", simple, id),
    ] {
        assert_eq!(
            query.sql(),
            r#"SELECT * FROM "simple" WHERE "simple"."id" = ?"#
        );
        assert_eq!(
            query.params().collect::<Vec<_>>(),
            [&SQLiteValue::Integer(4)]
        );
        let rows: Vec<SelectSimple> = db.all(query);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].id, rows[0].name.as_str()), (id, "a"));
    }
}

#[drizzle::test]
fn set_operation_operands_are_wrapped_only_when_needed(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let qb = drizzle::sqlite::builder::QueryBuilder::new::<SimpleSchema>();

    db.insert(simple)
        .values([
            InsertSimple::new("alice").with_id(1),
            InsertSimple::new("bob").with_id(2),
            InsertSimple::new("carol").with_id(3),
        ])
        .execute();

    // A plain compound and a left-to-right chain render as before.
    let plain = qb
        .select(simple.id)
        .from(simple)
        .union(qb.select(simple.id).from(simple));
    assert_eq!(
        plain.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" UNION SELECT "simple"."id" FROM "simple""#
    );
    let chain = qb
        .select(simple.id)
        .from(simple)
        .union(qb.select(simple.id).from(simple))
        .except(qb.select(simple.id).from(simple));
    assert_eq!(
        chain.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" UNION SELECT "simple"."id" FROM "simple" EXCEPT SELECT "simple"."id" FROM "simple""#
    );

    // SQLite rejects a parenthesized compound operand, so an operand that
    // carries its own ORDER BY / LIMIT becomes a derived table.
    let limited_left = db
        .select(simple.id)
        .from(simple)
        .order_by([asc(simple.id)])
        .limit(1)
        .union(qb.select(simple.id).from(simple).r#where(eq(simple.id, 3)));
    assert_eq!(
        limited_left.to_sql().sql(),
        r#"SELECT * FROM (SELECT "simple"."id" FROM "simple" ORDER BY "simple"."id" ASC LIMIT 1) UNION SELECT "simple"."id" FROM "simple" WHERE "simple"."id" = ?"#
    );
    let mut ids: Vec<i32> = limited_left.all();
    ids.sort_unstable();
    assert_eq!(ids, [1, 3]);

    let limited_right = db
        .select(simple.id)
        .from(simple)
        .r#where(eq(simple.id, 1))
        .union(
            qb.select(simple.id)
                .from(simple)
                .order_by([desc(simple.id)])
                .limit(1),
        );
    assert_eq!(
        limited_right.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" WHERE "simple"."id" = ? UNION SELECT * FROM (SELECT "simple"."id" FROM "simple" ORDER BY "simple"."id" DESC LIMIT 1)"#
    );
    let mut ids: Vec<i32> = limited_right.all();
    ids.sort_unstable();
    assert_eq!(ids, [1, 3]);

    // A compound right operand is grouped: {2} ∪ ({1,2,3} − {2}).
    let nested = db
        .select(simple.id)
        .from(simple)
        .r#where(eq(simple.id, 2))
        .union(
            qb.select(simple.id)
                .from(simple)
                .except(qb.select(simple.id).from(simple).r#where(eq(simple.id, 2))),
        );
    assert_eq!(
        nested.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" WHERE "simple"."id" = ? UNION SELECT * FROM (SELECT "simple"."id" FROM "simple" EXCEPT SELECT "simple"."id" FROM "simple" WHERE "simple"."id" = ?)"#
    );
    let mut ids: Vec<i32> = nested.all();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3]);
}

#[drizzle::test]
fn offset_without_limit_renders_unbounded_limit(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let qb = drizzle::sqlite::builder::QueryBuilder::new::<SimpleSchema>();

    db.insert(simple)
        .values([
            InsertSimple::new("alice").with_id(1),
            InsertSimple::new("bob").with_id(2),
            InsertSimple::new("carol").with_id(3),
        ])
        .execute();

    let skipped = db.select(simple.id).from(simple).offset(1);
    assert_eq!(
        skipped.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT -1 OFFSET 1"#
    );
    let ids: Vec<i32> = skipped.all();
    assert_eq!(ids.len(), 2);

    // After an explicit LIMIT the OFFSET follows it directly.
    let paged = db.select(simple.id).from(simple).limit(2).offset(1);
    assert_eq!(
        paged.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT 2 OFFSET 1"#
    );

    let compound = db
        .select(simple.id)
        .from(simple)
        .union(qb.select(simple.id).from(simple))
        .offset(2);
    assert_eq!(
        compound.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" UNION SELECT "simple"."id" FROM "simple" LIMIT -1 OFFSET 2"#
    );
    let ids: Vec<i32> = compound.all();
    assert_eq!(ids.len(), 1);
}

#[drizzle::test]
fn non_positive_pagination_is_sent_to_the_database(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([
            InsertSimple::new("alice").with_id(1),
            InsertSimple::new("bob").with_id(2),
            InsertSimple::new("carol").with_id(3),
        ])
        .execute();

    let none = db.select(simple.id).from(simple).limit(0);
    assert_eq!(
        none.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT 0"#
    );
    let ids: Vec<i32> = none.all();
    assert!(ids.is_empty());

    let from_start = db.select(simple.id).from(simple).offset(0);
    assert_eq!(
        from_start.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT -1 OFFSET 0"#
    );
    let ids: Vec<i32> = from_start.all();
    assert_eq!(ids.len(), 3);

    // SQLite reads a negative LIMIT as no limit and a negative OFFSET as 0.
    let unbounded = db
        .select(simple.id)
        .from(simple)
        .order_by(asc(simple.id))
        .limit(-1_i64)
        .offset(-2_i32);
    assert_eq!(
        unbounded.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" ORDER BY "simple"."id" ASC LIMIT -1 OFFSET -2"#
    );
    let ids: Vec<i32> = unbounded.all();
    assert_eq!(ids, [1, 2, 3]);
}

#[drizzle::test]
fn pagination_takes_untyped_placeholders(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;
    let page = db
        .select(simple.id)
        .from(simple)
        .limit(Placeholder::named("limit"))
        .offset(Placeholder::named("offset"));
    assert_eq!(
        page.to_sql().sql(),
        r#"SELECT "simple"."id" FROM "simple" LIMIT :limit OFFSET :offset"#
    );
}

#[drizzle::test]
fn repeated_named_placeholder_binds_one_value(db: &mut TestDb<SimpleSchema>) {
    let SimpleSchema { simple } = schema;

    db.insert(simple)
        .values([
            InsertSimple::new("alice").with_id(1),
            InsertSimple::new("bob").with_id(2),
        ])
        .execute();

    let name = simple.name.placeholder("name");
    let query = db
        .select(())
        .from(simple)
        .r#where(or(eq(simple.name, name), eq(simple.name, name)));
    assert_eq!(
        query.to_sql().sql(),
        r#"SELECT "simple"."id", "simple"."name" FROM "simple" WHERE ("simple"."name" = :name OR "simple"."name" = :name)"#
    );

    // Builder path: bind the placeholder on the SQL itself.
    let bound = query
        .to_sql()
        .bind([name.bind::<SQLiteValue<'_>, _, _>("bob")]);
    let rows: Vec<SelectSimple> = result!(db.all(bound))?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 2);

    // Prepared path.
    let prepared = query.prepare();
    let rows: Vec<SelectSimple> = prepared.all(drizzle_client!(), [name.bind("alice")]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 1);
}
