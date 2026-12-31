//! MySQL value, mutation-result, and detached-builder contracts.

use crate::common::schema::mysql::*;
use drizzle::core::{
    asc,
    expr::{concat, count, eq},
};
use drizzle::mysql::prelude::*;

#[drizzle::test]
fn mysql_values_and_mutation_metadata_round_trip(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, posts, .. } = schema;

    let inserted = db
        .insert(users)
        .value(
            InsertUser::new("Alice", true, Role::Admin, vec![1, 2, 3], -42, 9.5)
                .with_note(None::<String>),
        )
        .execute();
    let alice_id = inserted.last_insert_id().expect("AUTO_INCREMENT id");
    assert_eq!(inserted.affected_rows(), 1);

    db.insert(users)
        .value(
            InsertUser::new("Bob", true, Role::Member, vec![1, 2, 3], -42, 9.5)
                .with_note(None::<String>),
        )
        .execute();
    db.insert(posts)
        .value(InsertPost::new(alice_id, "Hello"))
        .execute();

    let alice: SelectUser = db
        .select(())
        .from(users)
        .r#where(eq(users.id, alice_id))
        .get()
        .expect("a row");
    assert_eq!(alice.name, "Alice");
    assert_eq!(alice.role, Role::Admin);
    assert_eq!(alice.note, None);
    assert_eq!(alice.payload, vec![1, 2, 3]);
    assert_eq!(alice.balance, -42);
    assert_eq!(alice.score, 9.5);

    let updated = db
        .update(users)
        .set(UpdateUser::default().with_note("updated"))
        .r#where(eq(users.id, alice_id))
        .execute();
    assert_eq!(updated.affected_rows(), 1);

    let updated: SelectUser = db
        .select(())
        .from(users)
        .r#where(eq(users.id, alice_id))
        .get()
        .expect("a row");
    assert_eq!(updated.note.as_deref(), Some("updated"));

    let deleted = db
        .delete(posts)
        .r#where(eq(posts.user_id, alice_id))
        .execute();
    assert_eq!(deleted.affected_rows(), 1);
    let user_count: i64 = db.select(count(users.id)).from(users).get();
    assert_eq!(user_count, 2);
}

#[drizzle::test]
fn partial_insert_select_round_trips(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, posts, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0),
            InsertUser::new("Bob", true, Role::Member, vec![], 0, 0.0),
        ])
        .execute();

    let selected = db.select((users.id, users.name)).from(users).detach();
    let inserted = db
        .insert(posts)
        .columns((posts.user_id, posts.title))
        .select(selected)
        .execute();
    assert_eq!(inserted.affected_rows(), 2);

    let rows: Vec<SelectPost> = db.select(()).from(posts).order_by(asc(posts.user_id)).all();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].title, "Alice");
    assert_eq!(rows[1].title, "Bob");
}

#[drizzle::test]
fn detached_builder_executes_through_the_mysql_driver(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .value(
            InsertUser::new("Alice", true, Role::Admin, vec![1, 2, 3], -42, 9.5)
                .with_note(None::<String>),
        )
        .execute();

    let detached = db.select(()).from(users).detach();
    let selected: Vec<SelectUser> = db.all(detached);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].name, "Alice");
}

#[drizzle::test]
fn mysql_executes_concat_and_standalone_offset(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0).with_note(None::<String>),
            InsertUser::new("Bob", true, Role::Member, vec![], 0, 0.0).with_note(None::<String>),
        ])
        .execute();

    let labels: Vec<String> = db
        .select(concat(users.name, "!"))
        .from(users)
        .order_by(asc(users.id))
        .offset(1)
        .all();

    assert_eq!(labels, ["Bob!"]);
}

#[MySQLTable(NAME = "insert_optional_rows")]
struct OptionalRows {
    #[column(PRIMARY, AUTO_INCREMENT)]
    id: u64,
    #[column(VARCHAR(32))]
    name: String,
    #[column(VARCHAR(32))]
    nickname: Option<String>,
    #[column(VARCHAR(32), DEFAULT = "guest")]
    role: Option<String>,
}

#[derive(MySQLSchema)]
struct InsertRowsSchema {
    optional_rows: OptionalRows,
}

#[drizzle::test]
fn multi_row_insert_lines_up_rows_that_omit_different_columns(db: &mut TestDb<InsertRowsSchema>) {
    let InsertRowsSchema { optional_rows } = schema;

    // Both rows set `nickname` and `role`, but `None` leaves a column to its
    // default without changing the row's type, so the rows name different
    // columns. Row 0's column list used to serve every row, which put row 1's
    // role into `nickname`.
    let insert = db.insert(optional_rows).values([
        InsertOptionalRows::new("a")
            .with_nickname(Some(String::from("A")))
            .with_role(None::<String>),
        InsertOptionalRows::new("b")
            .with_nickname(None::<String>)
            .with_role(Some(String::from("admin"))),
    ]);
    let sql = insert.to_sql().sql();
    assert!(
        sql.ends_with("(`name`, `nickname`, `role`) VALUES (?, ?, DEFAULT), (?, DEFAULT, ?)"),
        "{sql}"
    );
    insert.execute();

    let stored: Vec<SelectOptionalRows> = db
        .select(())
        .from(optional_rows)
        .order_by(asc(optional_rows.id))
        .all();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].nickname.as_deref(), Some("A"));
    assert_eq!(stored[0].role.as_deref(), Some("guest"));
    assert_eq!(stored[1].nickname, None);
    assert_eq!(stored[1].role.as_deref(), Some("admin"));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, MySQLEnum)]
enum MemberRole {
    #[default]
    Member,
    Admin,
}

// `Member.role: MemberRole` used to generate a column type named
// `MemberRole`, the enum's own name. Column types live in the table's module
// now: `member::Role`.
#[MySQLTable(NAME = "collision_members")]
struct Member {
    #[column(PRIMARY, AUTO_INCREMENT)]
    id: u64,
    #[column(ENUM)]
    role: MemberRole,
}

#[derive(MySQLSchema)]
struct MemberSchema {
    member: Member,
}

#[drizzle::test]
fn column_type_does_not_take_the_name_of_its_enum(db: &mut TestDb<MemberSchema>) {
    let MemberSchema { member } = schema;

    // `with_role` spells `MemberRole` beside the insert-state parameters.
    db.insert(member)
        .value(InsertMember::new(MemberRole::Member).with_role(MemberRole::Admin))
        .execute();

    let rows: Vec<SelectMember> = db.select(()).from(member).all();
    assert_eq!(rows[0].role, MemberRole::Admin);
    let roles: Vec<MemberRole> = db.select(member.role).from(member).all();
    assert_eq!(roles, [MemberRole::Admin]);

    let column: member::Role = member.role;
    assert_eq!(column, Member::role);
}

#[MySQLTable(NAME = "mysql_cycle_a")]
pub struct MySqlCycleA {
    #[column(PRIMARY)]
    pub id: u64,
    #[column(REFERENCES = MySqlCycleB::id)]
    pub b_id: Option<u64>,
}

#[MySQLTable(NAME = "mysql_cycle_b")]
pub struct MySqlCycleB {
    #[column(PRIMARY)]
    pub id: u64,
    #[column(REFERENCES = MySqlCycleA::id)]
    pub a_id: Option<u64>,
}

#[derive(MySQLSchema)]
pub struct MySqlCycleSchema {
    pub a: MySqlCycleA,
    pub b: MySqlCycleB,
}

/// Tables that reference each other in a cycle are a valid schema: they are
/// created with foreign-key checks off, and the checks hold afterwards.
#[drizzle::test]
fn tables_referencing_each_other_create(db: &mut TestDb<MySqlCycleSchema>) {
    let MySqlCycleSchema { a, b } = schema;
    db.insert(a).value(InsertMySqlCycleA::new(1)).execute();
    db.insert(b)
        .value(InsertMySqlCycleB::new(1).with_a_id(1))
        .execute();
    db.update(a)
        .set(UpdateMySqlCycleA::default().with_b_id(1))
        .r#where(eq(a.id, 1_u64))
        .execute();

    let dangling = result!(
        db.insert(b)
            .value(InsertMySqlCycleB::new(2).with_a_id(99))
            .execute()
    );
    assert!(dangling.is_err(), "foreign-key checks are back on");
}

#[MySQLTable(NAME = "probe_owners")]
struct ProbeOwner {
    #[column(PRIMARY)]
    id: i32,
    #[column(VARCHAR(255))]
    name: String,
}

// The nullable column comes first, so a matched row can lead with NULL.
#[MySQLTable(NAME = "probe_notes")]
struct ProbeNote {
    note: Option<String>,
    owner_id: i32,
}

#[derive(MySQLSchema)]
struct ProbeSchema {
    probe_owner: ProbeOwner,
    probe_note: ProbeNote,
}

#[drizzle::test]
fn left_join_matched_row_with_null_first_column(db: &mut TestDb<ProbeSchema>) {
    let ProbeSchema {
        probe_owner,
        probe_note,
    } = schema;

    db.insert(probe_owner)
        .values([InsertProbeOwner::new(1, "a"), InsertProbeOwner::new(2, "b")])
        .execute();
    db.insert(probe_note)
        .values([InsertProbeNote::new(1)])
        .execute();

    let rows: Vec<(SelectProbeOwner, Option<SelectProbeNote>)> = db
        .select(())
        .from(probe_owner)
        .left_join((probe_note, eq(probe_note.owner_id, probe_owner.id)))
        .order_by([asc(probe_owner.id)])
        .all();

    assert_eq!(rows.len(), 2);
    let note = rows[0].1.as_ref().expect("owner 1 has a note row");
    assert_eq!(note.note, None);
    assert_eq!(note.owner_id, 1);
    assert!(rows[1].1.is_none());
}

#[drizzle::test]
fn non_positive_pagination_is_sent_to_the_database(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0),
            InsertUser::new("Bob", true, Role::Member, vec![], 0, 0.0),
        ])
        .execute();

    let none = db.select(users.id).from(users).limit(0);
    assert_eq!(
        none.to_sql().sql(),
        "SELECT `test_users`.`id` FROM `test_users` LIMIT ?"
    );
    let ids: Vec<u64> = none.all();
    assert!(ids.is_empty());

    let from_start = db.select(users.id).from(users).offset(0);
    assert_eq!(
        from_start.to_sql().sql(),
        "SELECT `test_users`.`id` FROM `test_users` LIMIT 9223372036854775807 OFFSET ?"
    );
    let ids: Vec<u64> = from_start.all();
    assert_eq!(ids.len(), 2);

    // A negative value is written as a literal, and MySQL rejects it.
    let negative = db.select(users.id).from(users).limit(-1);
    assert_eq!(
        negative.to_sql().sql(),
        "SELECT `test_users`.`id` FROM `test_users` LIMIT -1"
    );
    let rows: Result<Vec<u64>, _> = result!(negative.all());
    assert!(rows.is_err(), "LIMIT must not be negative");
}

/// MySQL locks every row a query reads, so DISTINCT, aggregates and GROUP BY
/// can be locked, unlike on PostgreSQL.
#[drizzle::test]
fn distinct_aggregate_and_grouped_reads_can_lock(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0),
            InsertUser::new("Bob", true, Role::Member, vec![], 0, 0.0),
        ])
        .execute();

    let active: Vec<bool> = db
        .select_distinct(users.active)
        .from(users)
        .for_update()
        .all();
    assert_eq!(active, [true]);

    let total: Vec<i64> = db
        .select(drizzle::core::expr::count(users.id))
        .from(users)
        .for_share()
        .all();
    assert_eq!(total, [2]);

    let grouped: Vec<(bool, i64)> = db
        .select((users.active, drizzle::core::expr::count(users.id)))
        .from(users)
        .group_by(users.active)
        .for_update()
        .all();
    assert_eq!(grouped, [(true, 2)]);
}

/// A scalar subquery selected as a column is parenthesized and decodes as an
/// `Option`, like drizzle-orm's `| null`; a correlated one is evaluated per
/// row.
#[drizzle::test]
fn count_is_selectable_as_a_column(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, posts, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0),
            InsertUser::new("Bob", false, Role::Member, vec![], 0, 0.0),
        ])
        .execute();
    let ids: Vec<u64> = db
        .select(users.id)
        .from(users)
        .r#where(eq(users.name, "Alice"))
        .all();
    let alice = ids[0];
    db.insert(posts)
        .values([InsertPost::new(alice, "one"), InsertPost::new(alice, "two")])
        .execute();

    // A handle that runs SQL through `&mut self` cannot also be borrowed for
    // a subquery; a transaction can, as it takes `&self`.
    let rows: Result<Vec<(String, Option<i64>)>, _> = result!(db.transaction(
        drizzle::mysql::TransactionConfig::default(),
        |tx| {
            let query = tx
                .select((
                    users.name,
                    drizzle::core::expr::alias(
                        tx.count(posts).r#where(eq(posts.user_id, users.id)),
                        "post_count",
                    ),
                ))
                .from(users)
                .order_by(asc(users.id));
            assert_eq!(
                query.to_sql().sql(),
                "SELECT `test_users`.`name`, (SELECT COUNT(*) FROM `test_posts` WHERE \
                 `test_posts`.`user_id` = `test_users`.`id`) AS `post_count` FROM `test_users` \
                 ORDER BY `test_users`.`id` ASC"
            );
            result!(query.all())
        }
    ));
    assert_eq!(
        rows.expect("count as a column"),
        [("Alice".to_string(), Some(2)), ("Bob".to_string(), Some(0))]
    );
}

#[drizzle::test]
fn count_runs_and_nests_as_a_subquery(db: &mut TestDb<TestSchema>) {
    let TestSchema { users, .. } = schema;
    db.insert(users)
        .values([
            InsertUser::new("Alice", true, Role::Admin, vec![], 0, 0.0),
            InsertUser::new("Bob", false, Role::Member, vec![], 2, 0.0),
            InsertUser::new("Carol", true, Role::Member, vec![], 10, 0.0),
        ])
        .execute();

    let all = db.count(users);
    assert_eq!(all.to_sql().sql(), "SELECT COUNT(*) FROM `test_users`");
    let total: i64 = all.get();
    assert_eq!(total, 3);

    let filtered = db.count(users).r#where(eq(users.active, true));
    assert_eq!(
        filtered.to_sql().sql(),
        "SELECT COUNT(*) FROM `test_users` WHERE `test_users`.`active` = ?"
    );
    let active: i64 = filtered.get();
    assert_eq!(active, 2);

    // A handle that runs SQL through `&mut self` cannot also be borrowed for
    // a subquery; a transaction's `count` can, as it takes `&self`.
    let below_total: Result<Vec<String>, _> = result!(db.transaction(
        drizzle::mysql::TransactionConfig::default(),
        |tx| {
            result!(
                tx.select(users.name)
                    .from(users)
                    .r#where(drizzle::core::expr::lt(users.balance, tx.count(users)))
                    .order_by(asc(users.id))
                    .all()
            )
        }
    ));
    assert_eq!(below_total.expect("count as a subquery"), ["Alice", "Bob"]);
}
