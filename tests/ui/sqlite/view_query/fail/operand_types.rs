use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct User {
    #[column(PRIMARY)]
    id: i64,
    name: String,
}

// The functions check their arguments at any depth.
#[SQLiteView(query(
    select(User::id),
    from(User),
    filter(or(is_null(User::name), and(eq(User::name, "a"), eq(User::id, "b"))))
))]
struct Mismatch {
    id: i64,
}

fn main() {}
