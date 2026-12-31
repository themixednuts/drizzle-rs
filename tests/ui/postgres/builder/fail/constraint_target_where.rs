use drizzle::core::expr::gt;
use drizzle::postgres::{builder::QueryBuilder, prelude::*};

#[PostgresTable]
struct Users {
    #[column(PRIMARY)]
    id: i32,
    #[column(UNIQUE)]
    name: String,
}

#[derive(PostgresSchema)]
struct Schema {
    users: Users,
}

fn main() {
    let qb = QueryBuilder::new::<Schema>();
    let Schema { users } = Schema::new();
    // `ON CONFLICT ON CONSTRAINT name` takes no WHERE.
    let _ = qb
        .insert(users)
        .values([InsertUsers::new(1, "a")])
        .on_conflict_on_constraint(users.name)
        .r#where(gt(users.id, 0))
        .do_nothing();
}
