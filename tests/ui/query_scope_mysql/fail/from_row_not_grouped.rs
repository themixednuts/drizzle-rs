use drizzle::mysql::mysql_sync::Drizzle;
use drizzle::mysql::prelude::*;

#[MySQLTable]
struct Users {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    name: String,
    #[column(VARCHAR(255))]
    email: Option<String>,
}

#[MySQLTable]
struct Posts {
    #[column(PRIMARY)]
    id: u64,
    #[column(VARCHAR(255))]
    title: String,
    #[column(VARCHAR(255))]
    content: Option<String>,
    author_id: u64,
}

#[derive(MySQLSchema)]
struct Schema {
    users: Users,
    posts: Posts,
}

#[derive(MySQLFromRow)]
#[from(Users)]
struct Contact {
    name: String,
    email: Option<String>,
}

fn check(db: Drizzle<mysql::Conn, Schema>, Schema { users, .. }: Schema) {
    // `Contact` reads `email`, which is not grouped.
    let _: drizzle::Result<Vec<Contact>> = db
        .select(Contact::Select)
        .from(users)
        .group_by(users.name)
        .all();
}

fn main() {
    let _ = check;
}
