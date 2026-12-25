use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i32,
}

// The fragments of `macro_rules!` macros arrive in invisible groups.
macro_rules! table {
    ($struct:ident, $name:literal, $default:expr, $reference:expr, $action:expr) => {
        #[SQLiteTable(name = $name)]
        struct $struct {
            #[column(name = $name, default = $default)]
            value: i32,
            #[column(references = $reference, on_delete = $action)]
            user_id: i32,
        }
    };
}

table!(Posts, "posts", 5, Users::id, "CASCADE");

fn main() {
    let sql = Posts::ddl_sql();
    assert!(sql.contains("`posts` INTEGER DEFAULT 5"), "{sql}");
    assert!(sql.contains("ON DELETE CASCADE"), "{sql}");
}
