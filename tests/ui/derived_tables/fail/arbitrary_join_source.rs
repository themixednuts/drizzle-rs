use drizzle::core::SQL;
use drizzle::sqlite::prelude::SQLiteValue;
use drizzle_core::JoinSource;

fn require_join_source<'a, Source: JoinSource<'a, SQLiteValue<'a>>>(_: Source) {}

fn main() {
    let raw: SQL<'_, SQLiteValue<'_>> = SQL::raw("bogus");
    require_join_source(raw);
}
