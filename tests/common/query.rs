/// Cross-dialect relational behavior suite.
///
/// Each dialect invokes this once with its table and schema macros. The test
/// body is deliberately shared; dialect folders contain only the invocation
/// and any SQL-shape tests unique to that dialect.
macro_rules! shared_relational_query_suite {
    ($dialect:ident, $table:ident, $schema:ident, $integer:path, $transaction_config:expr) => {
        mod shared_relational_query {
            use super::*;

            #[$table(NAME = "shared_query_users")]
            struct SharedQueryUser {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                #[column(REFERENCES = SharedQueryUser::id, RELATION = "reports")]
                manager_id: Option<i32>,
            }

            #[$table(NAME = "shared_query_posts")]
            struct SharedQueryPost {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = SharedQueryUser::id, RELATION = "posts")]
                author_id: i32,
                title: String,
                rank: i32,
            }

            #[$table(NAME = "shared_query_tags")]
            struct SharedQueryTag {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[$table(NAME = "shared_query_post_tags")]
            struct SharedQueryPostTag {
                #[column(REFERENCES = SharedQueryPost::id)]
                post_id: i32,
                #[column(REFERENCES = SharedQueryTag::id)]
                tag_id: i32,
            }

            #[derive($schema)]
            struct SharedRelationalSchema {
                users: SharedQueryUser,
                posts: SharedQueryPost,
                tags: SharedQueryTag,
                post_tags: SharedQueryPostTag,
            }

            #[drizzle::test($dialect)]
            fn shared_relational_behavior(db: &mut TestDb<SharedRelationalSchema>) {
                let SharedRelationalSchema {
                    users,
                    posts,
                    tags,
                    post_tags,
                } = schema;

                db.insert(users)
                    .values([
                        InsertSharedQueryUser::new("Alice").with_id(1),
                        InsertSharedQueryUser::new("Carol").with_id(3),
                    ])
                    .execute();
                db.insert(users)
                    .value(
                        InsertSharedQueryUser::new("Bob")
                            .with_id(2)
                            .with_manager_id(1),
                    )
                    .execute();
                db.insert(posts)
                    .values([
                        InsertSharedQueryPost::new(1, "A-1", 2).with_id(10),
                        InsertSharedQueryPost::new(1, "A-2", 1).with_id(11),
                        InsertSharedQueryPost::new(2, "B-1", 1).with_id(12),
                    ])
                    .execute();
                db.insert(tags)
                    .values([
                        InsertSharedQueryTag::new("rust").with_id(20),
                        InsertSharedQueryTag::new("sql").with_id(21),
                    ])
                    .execute();
                db.insert(post_tags)
                    .values([
                        InsertSharedQueryPostTag::new(10, 20),
                        InsertSharedQueryPostTag::new(10, 21),
                    ])
                    .execute();

                let filtered = db
                    .query(users)
                    .r#where(eq(users.name, "Alice"))
                    .with(
                        users
                            .posts()
                            .r#where(eq(posts.rank, 1))
                            .order_by(asc(posts.rank))
                            .limit(1)
                            .with(posts.tags()),
                    )
                    .find_many();
                assert_eq!(filtered.len(), 1);
                assert_eq!(filtered[0].posts.len(), 1);
                assert_eq!(filtered[0].posts[0].title, "A-2");
                assert!(filtered[0].posts[0].tags.is_empty());

                let posts_with_authors = db
                    .query(posts)
                    .order_by(asc(posts.id))
                    .with(posts.author())
                    .find_many();
                assert_eq!(posts_with_authors.len(), 3);
                assert_eq!(posts_with_authors[0].author.name, "Alice");

                let nested_one = db
                    .query(posts)
                    .r#where(eq(posts.id, 12))
                    .with(posts.author().with(users.manager()))
                    .find_first()
                    .unwrap();
                assert_eq!(nested_one.author.name, "Bob");
                assert_eq!(
                    nested_one
                        .author
                        .manager
                        .as_ref()
                        .map(|manager| manager.name.as_str()),
                    Some("Alice")
                );

                let reports = db
                    .query(users)
                    .r#where(eq(users.id, 1))
                    .with(users.reports().order_by(asc(users.id)))
                    .find_first()
                    .unwrap();
                assert_eq!(reports.reports.len(), 1);
                assert_eq!(reports.reports[0].name, "Bob");

                let no_manager = db
                    .query(users)
                    .r#where(eq(users.id, 3))
                    .with(users.manager())
                    .find_first()
                    .unwrap();
                assert!(no_manager.manager.is_none());
                let missing = db.query(users).r#where(eq(users.id, 999)).find_first();
                assert!(missing.is_none());

                let empty = db
                    .query(users)
                    .r#where(eq(users.id, 3))
                    .with(users.posts())
                    .find_first()
                    .unwrap();
                assert!(empty.posts.is_empty());

                let tagged = db
                    .query(posts)
                    .r#where(eq(posts.id, 10))
                    .with(posts.tags().order_by(asc(tags.id)))
                    .find_first()
                    .unwrap();
                assert_eq!(tagged.tags.len(), 2);

                let partial = db
                    .query(users)
                    .columns(users.columns().name())
                    .order_by(asc(users.id))
                    .find_many();
                assert_eq!(partial.len(), 3);
                assert_eq!(partial[0].name.as_deref(), Some("Alice"));
                assert!(partial[0].id.is_none());

                let name = users.name.placeholder("shared_name");
                let root_limit = drizzle::core::Placeholder::typed::<$integer>("shared_root_limit");
                let post_limit = drizzle::core::Placeholder::typed::<$integer>("shared_post_limit");
                let prepared = db
                    .query(users)
                    .r#where(eq(users.name, name))
                    .with(users.posts().order_by(asc(posts.id)).limit(post_limit))
                    .limit(root_limit)
                    .prepare();
                let prepared_rows = prepared.find_many(
                    drizzle_client!(),
                    [name.bind("Alice"), root_limit.bind(1), post_limit.bind(1)],
                );
                assert_eq!(prepared_rows.len(), 1);
                assert_eq!(prepared_rows[0].posts.len(), 1);
            }

            #[drizzle::test($dialect)]
            fn relational_queries_share_transaction_state_and_obey_rollback(
                db: &mut TestDb<SharedRelationalSchema>,
            ) {
                let SharedRelationalSchema { users, posts, .. } = schema;
                let rolled_back: drizzle::Result<()> =
                    result!(db.transaction($transaction_config, |tx| {
                        result!(
                            tx.insert(users)
                                .value(InsertSharedQueryUser::new("transactional").with_id(1))
                                .execute()
                        )?;
                        result!(
                            tx.insert(posts)
                                .value(
                                    InsertSharedQueryPost::new(
                                        1,
                                        "visible inside transaction",
                                        1,
                                    )
                                    .with_id(10),
                                )
                                .execute()
                        )?;

                        let user = result!(
                            tx.query(users)
                                .r#where(eq(users.id, 1))
                                .with(users.posts())
                                .find_first()
                        )?
                        .expect("inserted user is visible to its transaction");
                        assert_eq!(user.posts.len(), 1);
                        assert_eq!(user.posts[0].title, "visible inside transaction");

                        Err(drizzle::error::DrizzleError::Other(
                            "rollback relational state".into(),
                        ))
                    }));
                assert!(matches!(
                    rolled_back,
                    Err(drizzle::error::DrizzleError::Other(message))
                        if message == "rollback relational state"
                ));

                let users_after_rollback = db.query(users).with(users.posts()).find_many();
                assert!(users_after_rollback.is_empty());
                let posts_after_rollback: Vec<SelectSharedQueryPost> =
                    db.select(()).from(posts).all();
                assert!(posts_after_rollback.is_empty());
            }
        }
    };
}

/// Cross-dialect relational Query API coverage for views.
macro_rules! shared_view_query_suite {
    ($dialect:ident, $table:ident, $view:ident, $schema:ident) => {
        mod shared_view_query {
            use super::*;

            #[$table(NAME = "shared_query_view_source")]
            struct SharedQueryViewSource {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[$view(
                NAME = "shared_query_names",
                DEFINITION = "SELECT id, name FROM shared_query_view_source"
            )]
            struct SharedQueryName {
                id: i32,
                name: String,
            }

            #[derive($schema)]
            struct SharedViewQuerySchema {
                source: SharedQueryViewSource,
                names: SharedQueryName,
            }

            #[drizzle::test($dialect)]
            fn relational_query_supports_views(db: &mut TestDb<SharedViewQuerySchema>) {
                let SharedViewQuerySchema { source, names } = schema;

                db.insert(source)
                    .values([
                        InsertSharedQueryViewSource::new("Charlie").with_id(3),
                        InsertSharedQueryViewSource::new("Alice").with_id(1),
                        InsertSharedQueryViewSource::new("Bob").with_id(2),
                    ])
                    .execute();

                let rows = db.query(names).order_by(asc(names.id)).find_many();

                assert_eq!(rows.len(), 3);
                assert_eq!(rows[0].name, "Alice");
                assert_eq!(rows[1].name, "Bob");
                assert_eq!(rows[2].name, "Charlie");

                let bob = db
                    .query(names)
                    .r#where(eq(names.id, 2))
                    .find_first()
                    .expect("view row");
                assert_eq!(bob.name, "Bob");
            }
        }
    };
}

pub(crate) use {shared_relational_query_suite, shared_view_query_suite};

/// Relations over UUID keys, through a junction, and between tables that
/// reference each other.
macro_rules! shared_relation_key_suite {
    ($dialect:ident, $table:ident, $schema:ident) => {
        mod shared_relation_keys {
            use super::*;

            #[cfg(feature = "uuid")]
            mod uuid_keys {
                use super::*;
                use uuid::Uuid;

                #[$table(NAME = "query_uuid_writers")]
                struct Writer {
                    #[column(PRIMARY, DEFAULT_FN = Uuid::new_v4)]
                    id: Uuid,
                    name: String,
                }

                #[$table(NAME = "query_uuid_articles")]
                struct Article {
                    #[column(PRIMARY, DEFAULT_FN = Uuid::new_v4)]
                    id: Uuid,
                    title: String,
                    #[column(REFERENCES = Writer::id)]
                    writer_id: Option<Uuid>,
                }

                #[$table(NAME = "query_uuid_topics")]
                struct Topic {
                    #[column(PRIMARY, DEFAULT_FN = Uuid::new_v4)]
                    id: Uuid,
                    name: String,
                }

                #[$table(NAME = "query_uuid_article_topics")]
                struct ArticleTopic {
                    #[column(PRIMARY, REFERENCES = Article::id)]
                    article_id: Uuid,
                    #[column(PRIMARY, REFERENCES = Topic::id)]
                    topic_id: Uuid,
                }

                #[derive($schema)]
                struct UuidSchema {
                    writers: Writer,
                    articles: Article,
                    topics: Topic,
                    article_topics: ArticleTopic,
                }

                #[drizzle::test($dialect)]
                fn uuid_keys_load_relations(db: &mut TestDb<UuidSchema>) {
                    let UuidSchema {
                        writers,
                        articles,
                        topics,
                        article_topics,
                    } = schema;
                    let [ada, bob, first, second, tech, art] =
                        [1, 2, 3, 4, 5, 6].map(Uuid::from_u128);
                    db.insert(writers)
                        .values([
                            InsertWriter::new("Ada").with_id(ada),
                            InsertWriter::new("Bob").with_id(bob),
                        ])
                        .execute();
                    db.insert(articles)
                        .values([
                            InsertArticle::new("First")
                                .with_id(first)
                                .with_writer_id(ada),
                            InsertArticle::new("Second")
                                .with_id(second)
                                .with_writer_id(ada),
                        ])
                        .execute();
                    db.insert(topics)
                        .values([
                            InsertTopic::new("Tech").with_id(tech),
                            InsertTopic::new("Art").with_id(art),
                        ])
                        .execute();
                    db.insert(article_topics)
                        .values([
                            InsertArticleTopic::new(first, tech),
                            InsertArticleTopic::new(first, art),
                        ])
                        .execute();

                    let loaded = db
                        .query(writers)
                        .with(writers.articles().order_by(asc(articles.title)))
                        .order_by(asc(writers.name))
                        .find_many();
                    assert_eq!(loaded.len(), 2);
                    assert_eq!((loaded[0].id, loaded[1].id), (ada, bob));
                    let written: Vec<_> = loaded[0]
                        .articles
                        .iter()
                        .map(|article| (article.id, article.title.as_str(), article.writer_id))
                        .collect();
                    assert_eq!(
                        written,
                        [(first, "First", Some(ada)), (second, "Second", Some(ada))]
                    );
                    assert!(loaded[1].articles.is_empty());

                    let article = db
                        .query(articles)
                        .with(articles.topics().order_by(asc(topics.name)))
                        .r#where(eq(articles.id, first))
                        .find_first()
                        .expect("an article");
                    let about: Vec<_> = article
                        .topics
                        .iter()
                        .map(|topic| (topic.id, topic.name.as_str()))
                        .collect();
                    assert_eq!(about, [(art, "Art"), (tech, "Tech")]);
                }
            }

            #[$table(NAME = "query_mutual_users")]
            struct Member {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                #[column(REFERENCES = Squad::id)]
                current_squad_id: Option<i32>,
            }

            #[$table(NAME = "query_mutual_squads")]
            struct Squad {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                #[column(REFERENCES = Member::id)]
                owner_id: Option<i32>,
            }

            #[derive($schema)]
            struct MutualQuerySchema {
                members: Member,
                squads: Squad,
            }

            /// Members and squads have keys to each other: a member's current squad, a
            /// squad's owner. Every relation loads, nested through the cycle too.
            #[drizzle::test($dialect)]
            fn relations_load_between_tables_keyed_to_each_other(
                db: &mut TestDb<MutualQuerySchema>,
            ) {
                let MutualQuerySchema { members, squads } = schema;
                db.insert(members)
                    .values([
                        InsertMember::new("Ada").with_id(1),
                        InsertMember::new("Bob").with_id(2),
                    ])
                    .execute();
                db.insert(squads)
                    .value(InsertSquad::new("Core").with_id(7).with_owner_id(1))
                    .execute();
                db.update(members)
                    .set(UpdateMember::default().with_current_squad_id(7))
                    .r#where(true)
                    .execute();

                let ada = db
                    .query(members)
                    .with(members.current_squad().with(squads.owner()))
                    .with(members.owner_squads())
                    .r#where(eq(members.id, 1))
                    .find_first()
                    .expect("Ada");
                let squad = ada.current_squad.as_ref().expect("Ada's squad");
                assert_eq!(squad.name, "Core");
                assert_eq!(squad.owner.as_ref().expect("an owner").name, "Ada");
                assert_eq!(ada.owner_squads.len(), 1);

                let core = db
                    .query(squads)
                    .with(squads.current_squad_members())
                    .find_first()
                    .expect("Core");
                let mut names: Vec<_> = core
                    .current_squad_members
                    .iter()
                    .map(|member| member.name.as_str())
                    .collect();
                names.sort_unstable();
                assert_eq!(names, ["Ada", "Bob"]);
            }
        }
    };
}

pub(crate) use shared_relation_key_suite;
