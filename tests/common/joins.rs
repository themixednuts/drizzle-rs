/// Joins that take their condition from a foreign key, and what they decode to.
macro_rules! shared_join_suite {
    ($dialect:ident, $table:ident, $schema:ident, $from_row:ident) => {
        mod shared_joins {
            use super::*;
            use drizzle::core::expr::eq;
            use drizzle::core::natural;
            use $crate::common::helpers::sql_shape;

            // `Author::id` is `author_key` in the database.
            #[$table(NAME = "join_authors")]
            struct Author {
                #[column(PRIMARY, DEFAULT = 0, NAME = "author_key")]
                id: i32,
                name: String,
            }

            #[$table(NAME = "join_books")]
            struct Book {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = Author::id)]
                author_id: i32,
                title: String,
                subtitle: Option<String>,
            }

            #[$table(NAME = "join_genres")]
            struct Genre {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                label: String,
            }

            #[$table(NAME = "join_book_genres")]
            struct BookGenre {
                #[column(PRIMARY, REFERENCES = Book::id)]
                book_id: i32,
                #[column(PRIMARY, REFERENCES = Genre::id)]
                genre_id: i32,
            }

            // The nullable column comes first, so a matched row can lead with
            // NULL.
            #[$table(NAME = "join_notes")]
            struct Note {
                note: Option<String>,
                author_id: i32,
            }

            #[derive($schema)]
            struct LibrarySchema {
                authors: Author,
                books: Book,
                genres: Genre,
                book_genres: BookGenre,
                notes: Note,
            }

            #[derive($from_row, Debug, Default, PartialEq)]
            struct Written {
                #[column(Author::name)]
                author: String,
                #[column(Book::title)]
                title: String,
                #[column(Book::subtitle)]
                subtitle: Option<String>,
            }

            /// Ann wrote "One" (with a subtitle) and "Two", Bob "Three", Cy
            /// nothing.
            macro_rules! seed {
                ($db:ident, $authors:ident, $books:ident) => {
                    for (id, name) in [(1, "Ann"), (2, "Bob"), (3, "Cy")] {
                        result!(
                            $db.insert($authors)
                                .value(InsertAuthor::new(name).with_id(id))
                                .execute()
                        )?;
                    }
                    result!(
                        $db.insert($books)
                            .value(InsertBook::new(1, "One").with_id(1).with_subtitle("Start"),)
                            .execute()
                    )?;
                    result!(
                        $db.insert($books)
                            .values([
                                InsertBook::new(1, "Two").with_id(2),
                                InsertBook::new(2, "Three").with_id(3),
                            ])
                            .execute()
                    )?;
                };
            }

            #[drizzle::test($dialect)]
            fn a_bare_join_follows_the_foreign_key(db: &mut TestDb<LibrarySchema>) {
                let LibrarySchema { authors, books, .. } = schema;
                seed!(db, authors, books);

                let written = |author: &str, title: &str, subtitle: Option<&str>| Written {
                    author: author.to_string(),
                    title: title.to_string(),
                    subtitle: subtitle.map(str::to_string),
                };
                // From the referenced table; the key is `author_key`.
                let query = db
                    .select(Written::default())
                    .from(authors)
                    .join(books)
                    .order_by(books.id);
                assert!(
                    sql_shape(&query.to_sql().sql())
                        .contains("JOINjoin_booksONjoin_books.author_id=join_authors.author_key"),
                    "{}",
                    query.to_sql().sql()
                );
                let rows: Vec<Written> = query.all();
                assert_eq!(
                    rows,
                    [
                        written("Ann", "One", Some("Start")),
                        written("Ann", "Two", None),
                        written("Bob", "Three", None),
                    ]
                );

                // From the table that holds the key.
                let rows: Vec<Written> = db
                    .select(Written::default())
                    .from(books)
                    .inner_join(authors)
                    .r#where(eq(authors.name, "Bob"))
                    .all();
                assert_eq!(rows, [written("Bob", "Three", None)]);
            }

            #[drizzle::test($dialect)]
            fn joins_cross_a_junction_table(db: &mut TestDb<LibrarySchema>) {
                let LibrarySchema {
                    authors,
                    books,
                    genres,
                    book_genres,
                    ..
                } = schema;
                seed!(db, authors, books);
                db.insert(genres)
                    .values([
                        InsertGenre::new("art").with_id(1),
                        InsertGenre::new("poetry").with_id(2),
                    ])
                    .execute();
                db.insert(book_genres)
                    .values([
                        InsertBookGenre::new(1, 1),
                        InsertBookGenre::new(1, 2),
                        InsertBookGenre::new(3, 1),
                    ])
                    .execute();

                let expected = [("One", "art"), ("One", "poetry"), ("Three", "art")]
                    .map(|(title, label)| (title.to_string(), label.to_string()));
                let bare: Vec<(String, String)> = db
                    .select((books.title, genres.label))
                    .from(books)
                    .join(book_genres)
                    .join(genres)
                    .order_by((books.id, genres.id))
                    .all();
                assert_eq!(bare, expected);
                let written_out: Vec<(String, String)> = db
                    .select((books.title, genres.label))
                    .from(books)
                    .join((book_genres, eq(books.id, book_genres.book_id)))
                    .join((genres, eq(book_genres.genre_id, genres.id)))
                    .order_by((books.id, genres.id))
                    .all();
                assert_eq!(written_out, expected);
            }

            #[drizzle::test($dialect)]
            fn a_matched_row_may_start_with_null(db: &mut TestDb<LibrarySchema>) {
                let LibrarySchema {
                    authors,
                    books,
                    notes,
                    ..
                } = schema;
                seed!(db, authors, books);
                db.insert(notes).value(InsertNote::new(1)).execute();

                let rows: Vec<(SelectAuthor, Option<SelectNote>)> = db
                    .select(())
                    .from(authors)
                    .left_join((notes, eq(notes.author_id, authors.id)))
                    .order_by(authors.id)
                    .all();
                assert_eq!(rows.len(), 3);
                let note = rows[0].1.as_ref().expect("Ann has a note");
                assert_eq!((note.note.as_deref(), note.author_id), (None, 1));
                assert!(rows[1].1.is_none());
            }

            #[drizzle::test($dialect)]
            fn a_natural_join_has_no_condition(db: &mut TestDb<LibrarySchema>) {
                let LibrarySchema {
                    authors,
                    books,
                    notes,
                    ..
                } = schema;
                seed!(db, authors, books);
                db.insert(notes)
                    .value(InsertNote::new(1).with_note("prolific"))
                    .execute();

                // `author_id` is the only column that they share.
                let query = db
                    .select((books.title, notes.note))
                    .from(books)
                    .join(natural(notes))
                    .order_by(books.id);
                assert_eq!(
                    sql_shape(&query.to_sql().sql()),
                    "SELECTjoin_books.title,join_notes.noteFROMjoin_books\
                     NATURALJOINjoin_notesORDERBYjoin_books.id"
                );
                let rows: Vec<(String, Option<String>)> = query.all();
                assert_eq!(
                    rows,
                    ["One", "Two"].map(|title| (title.to_string(), Some("prolific".to_string())))
                );

                let titles: Vec<String> = db
                    .select(books.title)
                    .from(books)
                    .left_join(natural(notes))
                    .order_by(books.id)
                    .all();
                assert_eq!(titles, ["One", "Two", "Three"]);
            }

            #[$table(NAME = "join_users")]
            struct User {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                #[column(REFERENCES = Team::id)]
                team_id: Option<i32>,
            }

            #[$table(NAME = "join_teams")]
            struct Team {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                #[column(REFERENCES = User::id)]
                owner_id: Option<i32>,
            }

            #[derive($schema)]
            struct MutualSchema {
                users: User,
                teams: Team,
            }

            /// With two keys between the tables, the join names its condition.
            #[drizzle::test($dialect)]
            fn tables_may_reference_each_other(db: &mut TestDb<MutualSchema>) {
                let MutualSchema { users, teams } = schema;
                db.insert(users)
                    .value(InsertUser::new("Ada").with_id(1))
                    .execute();
                db.insert(teams)
                    .value(InsertTeam::new("Core").with_id(7).with_owner_id(1))
                    .execute();
                db.update(users)
                    .set(UpdateUser::default().with_team_id(7))
                    .r#where(eq(users.id, 1))
                    .execute();
                let dangling = result!(
                    db.insert(teams)
                        .value(InsertTeam::new("Lost").with_id(8).with_owner_id(99))
                        .execute()
                );
                assert!(dangling.is_err(), "both keys are enforced");

                let owners: Vec<(String, String)> = db
                    .select((teams.name, users.name))
                    .from(teams)
                    .join((users, eq(users.id, teams.owner_id)))
                    .all();
                assert_eq!(owners, [("Core".to_string(), "Ada".to_string())]);
            }

            #[$table(NAME = "join_regions")]
            struct Region {
                #[column(PRIMARY)]
                country: i32,
                #[column(PRIMARY)]
                code: i32,
                name: String,
            }

            #[$table(
                NAME = "join_shops",
                FOREIGN_KEY(columns(shop_country, shop_code), references(Region, country, code))
            )]
            struct Shop {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                shop_country: i32,
                shop_code: i32,
                label: String,
            }

            #[derive($schema)]
            struct CompositeSchema {
                regions: Region,
                shops: Shop,
            }

            /// Country and code differ, so a swapped pair would match nothing.
            #[drizzle::test($dialect)]
            fn a_bare_join_pairs_the_columns_of_a_composite_key(db: &mut TestDb<CompositeSchema>) {
                let CompositeSchema { regions, shops } = schema;
                db.insert(regions)
                    .value(InsertRegion::new(1, 2, "north"))
                    .execute();
                db.insert(shops)
                    .value(InsertShop::new(1, 2, "first").with_id(10))
                    .execute();

                let expected = [("first".to_string(), "north".to_string())];
                let from_shops: Vec<(String, String)> = db
                    .select((shops.label, regions.name))
                    .from(shops)
                    .join(regions)
                    .all();
                assert_eq!(from_shops, expected);
                let query = db
                    .select((shops.label, regions.name))
                    .from(regions)
                    .join(shops);
                assert!(
                    sql_shape(&query.to_sql().sql()).ends_with(
                        "JOINjoin_shopsONjoin_shops.shop_country=join_regions.country\
                         ANDjoin_shops.shop_code=join_regions.code"
                    ),
                    "{}",
                    query.to_sql().sql()
                );
                let from_regions: Vec<(String, String)> = query.all();
                assert_eq!(from_regions, expected);
            }
        }
    };
}

pub(crate) use shared_join_suite;
