use drizzle::core::expr::eq;
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::rusqlite::Drizzle;

#[SQLiteTable]
struct Users {
    #[column(primary)]
    id: i32,
    name: String,
}

#[SQLiteTable]
struct Posts {
    #[column(primary)]
    id: i32,
    author_id: i32,
    title: String,
}

#[derive(SQLiteSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

tag!(Names, "names");

fn check(db: Drizzle<Schema>, Schema { users, posts }: Schema) {
    // A user without posts has no title.
    macro_rules! titles {
        () => {
            db.select((posts.title,))
                .from(users)
                .left_join((posts, eq(posts.author_id, users.id)))
        };
    }
    let _: drizzle::Result<Vec<(String,)>> =
        db.select((users.name,)).from(users).union(titles!()).all();

    let names = db.select((users.name,)).from(users).alias(Names);
    let _: drizzle::Result<Vec<(String,)>> = db.select(()).from(names).union(titles!()).all();
}

fn main() {
    let _ = check;
}
