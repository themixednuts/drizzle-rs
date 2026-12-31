use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct User {
    #[column(PRIMARY)]
    id: i64,
    name: String,
}

#[SQLiteView(query(select(User::id), from(User), filter(eq(User::id))))]
struct MissingArgument {
    id: i64,
}

#[SQLiteView(query(select(User::id), from(User), filter(in_array(User::id, []))))]
struct EmptyList {
    id: i64,
}

#[SQLiteView(query(select(User::id), from(User), filter(desc(User::id))))]
struct Direction {
    id: i64,
}

#[SQLiteView(query(select(lower(User::name)), from(User)))]
struct Unknown {
    name: String,
}

#[SQLiteView(query(select(User::id), from(User), offset(2)))]
struct OffsetAlone {
    id: i64,
}

fn main() {}
