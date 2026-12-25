//! What a crate without `std` or a driver can do: declare a schema with every
//! macro and build queries. `just test::no-std` checks it for a target that
//! has no `std`.

#![no_std]

extern crate alloc;

macro_rules! schema {
    ($module:ident, $table:ident, $schema:ident, $view:ident, $index:ident, $row:ident, $enum:ident, $dialect:ident) => {
        pub mod $module {
            use alloc::string::String;
            use drizzle::core::ToSQL;
            use drizzle::core::expr::eq;
            use drizzle::$dialect::builder::QueryBuilder;
            use drizzle::$dialect::prelude::*;

            #[derive($enum, Clone, Copy, Debug, Default, PartialEq)]
            pub enum Role {
                #[default]
                User,
                Admin,
            }

            #[$table]
            pub struct Users {
                #[column(primary)]
                pub id: i32,
                #[column(default = "x")]
                pub name: String,
                #[column(enum)]
                pub role: Role,
                pub age: Option<i32>,
            }

            #[$table]
            pub struct Posts {
                #[column(primary)]
                pub id: i32,
                #[column(references = Users::id)]
                pub user_id: i32,
            }

            #[$index]
            pub struct PostsUserIdx(Posts::user_id);

            #[$view(query(select(Users::id), from(Users)))]
            pub struct Ids {
                pub id: i32,
            }

            #[derive($row)]
            pub struct Row {
                pub id: i32,
            }

            #[derive($schema)]
            pub struct Schema {
                pub users: Users,
                pub posts: Posts,
                pub idx: PostsUserIdx,
                pub ids: Ids,
            }

            pub fn sql() -> String {
                let db = QueryBuilder::new::<Schema>();
                let Schema { users, .. } = Schema::new();
                db.select(users.id)
                    .from(users)
                    .r#where(eq(users.id, 1))
                    .to_sql()
                    .sql()
                    .into()
            }
        }
    };
}
#[cfg(feature = "sqlite")]
schema!(
    sqlite_schema,
    SQLiteTable,
    SQLiteSchema,
    SQLiteView,
    SQLiteIndex,
    SQLiteFromRow,
    SQLiteEnum,
    sqlite
);
#[cfg(feature = "postgres")]
schema!(
    postgres_schema,
    PostgresTable,
    PostgresSchema,
    PostgresView,
    PostgresIndex,
    PostgresFromRow,
    PostgresEnum,
    postgres
);
#[cfg(feature = "mysql")]
schema!(
    mysql_schema,
    MySQLTable,
    MySQLSchema,
    MySQLView,
    MySQLIndex,
    MySQLFromRow,
    MySQLEnum,
    mysql
);
