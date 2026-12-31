/// Enum columns of both kinds: stored by name, and with discriminants (stored
/// as integers on SQLite and PostgreSQL). `$level` lists the variants, because
/// MySQL's enums have no discriminants, and `$type_field` the schema field of
/// the type PostgreSQL creates for `UserRole`.
macro_rules! shared_enum_suite {
    (
        $dialect:ident, $table:ident, $schema:ident, $enum:ident, $from_row:ident,
        $(#[$repr:meta])? {$($level:tt)*}, {$($type_field:tt)*}
    ) => {
        mod shared_enums {
            use super::*;
            use drizzle::core::expr::{coalesce, eq, in_array, not_in_array};

            #[derive($enum, Debug, Clone, Copy, Default, PartialEq, Eq)]
            pub enum UserRole {
                #[default]
                Member,
                Admin,
                Owner,
            }

            #[derive($enum, Debug, Clone, Copy, PartialEq, Eq)]
            $(#[$repr])?
            pub enum Level {
                $($level)*
            }

            // The level comes first: an optional relation probes its first
            // column for NULL.
            #[$table(NAME = "shared_enum_users")]
            struct User {
                #[column(ENUM)]
                level: Level,
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(ENUM)]
                role: UserRole,
                #[column(ENUM)]
                previous_role: Option<UserRole>,
                #[column(ENUM)]
                previous_level: Option<Level>,
            }

            #[$table(NAME = "shared_enum_posts")]
            struct Post {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = User::id)]
                author_id: Option<i32>,
            }

            #[derive($schema)]
            struct EnumSchema {
                $($type_field)*
                users: User,
                posts: Post,
            }

            macro_rules! seed {
                ($db:ident, $users:ident) => {
                    result!(
                        $db.insert($users)
                            .values([
                                InsertUser::new(Level::Low, UserRole::Member).with_id(1),
                                InsertUser::new(Level::High, UserRole::Admin).with_id(2),
                            ])
                            .execute()
                    )?;
                    result!(
                        $db.insert($users)
                            .value(
                                InsertUser::new(Level::Top, UserRole::Owner)
                                    .with_id(3)
                                    .with_previous_role(UserRole::Admin)
                                    .with_previous_level(Level::High),
                            )
                            .execute()
                    )?;
                };
            }

            #[drizzle::test($dialect)]
            fn values_round_trip(db: &mut TestDb<EnumSchema>) {
                let EnumSchema { users, .. } = schema;
                seed!(db, users);

                let rows: Vec<SelectUser> = db.select(()).from(users).order_by(users.id).all();
                let rows: Vec<_> = rows
                    .iter()
                    .map(|row| (row.role, row.previous_role, row.level, row.previous_level))
                    .collect();
                assert_eq!(
                    rows,
                    [
                        (UserRole::Member, None, Level::Low, None),
                        (UserRole::Admin, None, Level::High, None),
                        (
                            UserRole::Owner,
                            Some(UserRole::Admin),
                            Level::Top,
                            Some(Level::High)
                        ),
                    ]
                );

                db.update(users)
                    .set(
                        UpdateUser::default()
                            .with_role(UserRole::Member)
                            .with_level(Level::High),
                    )
                    .r#where(eq(users.id, 3))
                    .execute();
                let changed: Option<SelectUser> =
                    db.select(()).from(users).r#where(eq(users.id, 3)).get();
                let changed = changed.expect("user 3");
                assert_eq!((changed.role, changed.level), (UserRole::Member, Level::High));
            }

            #[drizzle::test($dialect)]
            fn values_filter(db: &mut TestDb<EnumSchema>) {
                let EnumSchema { users, .. } = schema;
                seed!(db, users);

                macro_rules! ids {
                    ($condition:expr) => {{
                        let ids: Vec<i32> = result!(
                            db.select(users.id)
                                .from(users)
                                .r#where($condition)
                                .order_by(users.id)
                                .all()
                        )?;
                        ids
                    }};
                }
                assert_eq!(ids!(eq(users.role, UserRole::Admin)), [2]);
                assert_eq!(ids!(eq(users.level, Level::High)), [2]);
                assert_eq!(ids!(eq(users.previous_level, Level::High)), [3]);
                assert_eq!(
                    ids!(in_array(users.role, [UserRole::Member, UserRole::Owner])),
                    [1, 3]
                );
                assert_eq!(ids!(in_array(users.level, [Level::Low, Level::Top])), [1, 3]);
                assert_eq!(ids!(not_in_array(users.level, [Level::Low])), [2, 3]);
            }

            #[derive($from_row, Debug, PartialEq)]
            struct Roles {
                role: UserRole,
                previous_role: Option<UserRole>,
            }

            /// An enum is also a result by itself and a part of one.
            #[drizzle::test($dialect)]
            fn selected_columns_decode(db: &mut TestDb<EnumSchema>) {
                let EnumSchema { users, .. } = schema;
                seed!(db, users);

                let levels: Vec<Level> = db
                    .select(users.level)
                    .from(users)
                    .order_by(users.id)
                    .all();
                assert_eq!(levels, [Level::Low, Level::High, Level::Top]);
                let tuple: Option<(UserRole, Option<Level>)> = db
                    .select((users.role, users.previous_level))
                    .from(users)
                    .r#where(eq(users.id, 2))
                    .get();
                assert_eq!(tuple, Some((UserRole::Admin, None)));
                let row: Option<Roles> = db
                    .select(Roles::Select)
                    .from(users)
                    .r#where(eq(users.id, 3))
                    .get();
                assert_eq!(
                    row,
                    Some(Roles {
                        role: UserRole::Owner,
                        previous_role: Some(UserRole::Admin),
                    })
                );
            }

            /// An expression over an enum decodes as the stored name, also when
            /// no column says what the type is.
            #[drizzle::test($dialect)]
            fn values_are_expressions(db: &mut TestDb<EnumSchema>) {
                let EnumSchema { users, .. } = schema;
                seed!(db, users);

                let names: Vec<(String, String)> = db
                    .select((
                        coalesce(users.previous_role, UserRole::Member),
                        coalesce(UserRole::Owner, UserRole::Member),
                    ))
                    .from(users)
                    .r#where(eq(
                        coalesce(users.previous_role, UserRole::Admin),
                        UserRole::Admin,
                    ))
                    .order_by(users.id)
                    .all();
                let expected = ["Member", "Member", "Admin"]
                    .map(|role| (role.to_owned(), "Owner".to_owned()));
                assert_eq!(names, expected);
            }

            /// `User::role` has the type `user::Role`, not `UserRole`.
            #[drizzle::test($dialect)]
            fn column_type_does_not_take_the_name_of_its_enum(db: &mut TestDb<EnumSchema>) {
                let column: user::Role = schema.users.role;
                assert_eq!(column, User::role);
                // `with_role` spells `UserRole` beside the insert-state parameters.
                db.insert(schema.users)
                    .value(InsertUser::new(Level::Low, UserRole::Member).with_role(UserRole::Admin))
                    .execute();
                let rows: Vec<SelectUser> = db
                    .select(())
                    .from(schema.users)
                    .r#where(eq(column, UserRole::Admin))
                    .all();
                assert_eq!(rows.len(), 1);
            }

            #[cfg(feature = "query")]
            #[drizzle::test($dialect)]
            fn relational_queries_decode_enums(db: &mut TestDb<EnumSchema>) {
                let EnumSchema { users, posts, .. } = schema;
                seed!(db, users);
                db.insert(posts)
                    .value(InsertPost::new().with_id(1).with_author_id(3))
                    .execute();
                db.insert(posts)
                    .value(InsertPost::new().with_id(2))
                    .execute();

                let rows = db.query(users).order_by(asc(users.id)).find_many();
                assert_eq!((rows[1].role, rows[1].level), (UserRole::Admin, Level::High));

                let rows = db
                    .query(posts)
                    .with(posts.author())
                    .order_by(asc(posts.id))
                    .find_many();
                let author = rows[0].author.as_ref().expect("post 1 has an author");
                assert_eq!((author.role, author.level), (UserRole::Owner, Level::Top));
                assert_eq!(author.previous_role, Some(UserRole::Admin));
                assert!(rows[1].author.is_none());
            }
        }
    };
}

pub(crate) use shared_enum_suite;
