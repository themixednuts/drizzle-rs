use drizzle::sqlite::prelude::*;

#[SQLiteTable(name = "users")]
struct User {
    #[column(primary)]
    id: i32,
    team: String,
}

#[SQLiteView(query(
    select(User::team, count(()), count_distinct(User::id)),
    from(User),
    group_by(User::team),
    having(gt(count(()), 1)),
))]
struct Teams {
    team: String,
    users: i64,
    ids: i64,
}

fn main() {
    assert_eq!(
        Teams::VIEW_DEFINITION_SQL,
        r#"SELECT "users"."team" AS "team", COUNT(*) AS "users", COUNT(DISTINCT "users"."id") AS "ids" FROM "users" GROUP BY "users"."team" HAVING COUNT(*) > 1"#
    );
}
