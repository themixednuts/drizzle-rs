#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]
use crate::common::schema::sqlite::{
    Category, InsertCategory, InsertPost, InsertPostCategory, Post,
};
#[cfg(feature = "uuid")]
use crate::common::schema::sqlite::{Complex, InsertComplex, Role};
use drizzle::core::expr::*;
use drizzle::sqlite::prelude::*;

#[cfg(feature = "uuid")]
use std::array;
#[cfg(feature = "uuid")]
use uuid::Uuid;

#[cfg(not(feature = "uuid"))]
use crate::common::schema::sqlite::FullBlogSchema;
#[cfg(feature = "uuid")]
use crate::common::schema::sqlite::{ComplexPostSchema, FullBlogSchema};

#[cfg(feature = "uuid")]
#[derive(Debug, SQLiteFromRow, Default)]
struct AuthorPostResult {
    #[column(Complex::name)]
    author_name: String,
    #[column(Post::title)]
    post_title: String,
    #[column(Post::content)]
    post_content: Option<String>,
}

#[derive(Debug, SQLiteFromRow, Default)]
struct PostCategoryResult {
    #[column(Post::title)]
    post_title: String,
    #[column(Category::name)]
    category_name: String,
    #[column(Category::description)]
    category_description: Option<String>,
}

#[cfg(feature = "uuid")]
#[drizzle::test]
fn simple_inner_join(db: &mut TestDb<ComplexPostSchema>) {
    let ComplexPostSchema { complex, post } = schema;

    #[cfg(not(feature = "uuid"))]
    let (id1, id2, id3) = (1, 2, 3);
    #[cfg(feature = "uuid")]
    let [id1, id2, id3]: [Uuid; 3] = array::from_fn(|_| Uuid::new_v4());

    #[cfg(feature = "uuid")]
    let authors = vec![
        InsertComplex::new("alice", true, Role::User)
            .with_id(id1)
            .with_email("alice@example.com"),
        InsertComplex::new("bob", true, Role::User)
            .with_id(id2)
            .with_email("bob@example.com"),
        InsertComplex::new("charlie", true, Role::User)
            .with_id(id3)
            .with_email("charlie@example.com"),
    ];

    let author_result = db.insert(complex).values(authors).execute();
    assert_eq!(author_result, 3);

    let posts = vec![
        InsertPost::new("Alice's First Post", true)
            .with_content("Content by Alice")
            .with_author_id(id1),
        InsertPost::new("Bob's Adventure", true)
            .with_content("Travel blog by Bob")
            .with_author_id(id2),
        InsertPost::new("Alice's Second Post", true)
            .with_content("More content by Alice")
            .with_author_id(id1),
    ];

    let post_result = db.insert(post).values(posts).execute();
    assert_eq!(post_result, 3);

    // Test inner join: only authors with posts should appear
    let join_results: Vec<AuthorPostResult> = db
        .select(AuthorPostResult::default())
        .from(complex)
        .inner_join((post, eq(complex.id, post.author_id)))
        .order_by((asc(complex.name), asc(post.title)))
        .all();

    // Should have 3 results (Alice: 2 posts, Bob: 1 post) - Charlie excluded because no posts
    assert_eq!(join_results.len(), 3);

    // Verify Alice's posts
    assert_eq!(join_results[0].author_name, "alice");
    assert_eq!(join_results[0].post_title, "Alice's First Post");
    assert_eq!(
        join_results[0].post_content,
        Some("Content by Alice".to_string())
    );

    assert_eq!(join_results[1].author_name, "alice");
    assert_eq!(join_results[1].post_title, "Alice's Second Post");
    assert_eq!(
        join_results[1].post_content,
        Some("More content by Alice".to_string())
    );

    // Verify Bob's post
    assert_eq!(join_results[2].author_name, "bob");
    assert_eq!(join_results[2].post_title, "Bob's Adventure");
    assert_eq!(
        join_results[2].post_content,
        Some("Travel blog by Bob".to_string())
    );

    // Verify that we can filter join results
    let alice_posts: Vec<AuthorPostResult> = db
        .select(AuthorPostResult::default())
        .from(complex)
        .inner_join((post, eq(complex.id, post.author_id)))
        .r#where(eq(complex.name, "alice"))
        .all();

    assert_eq!(alice_posts.len(), 2);
    alice_posts.iter().for_each(|result| {
        assert_eq!(result.author_name, "alice");
    });
}

#[cfg(feature = "uuid")]
#[drizzle::test]
fn auto_fk_join(db: &mut TestDb<ComplexPostSchema>) {
    let ComplexPostSchema { complex, post } = schema;

    let [id1, id2, id3]: [Uuid; 3] = array::from_fn(|_| Uuid::new_v4());

    let authors = vec![
        InsertComplex::new("alice", true, Role::User)
            .with_id(id1)
            .with_email("alice@example.com"),
        InsertComplex::new("bob", true, Role::User)
            .with_id(id2)
            .with_email("bob@example.com"),
        InsertComplex::new("charlie", true, Role::User)
            .with_id(id3)
            .with_email("charlie@example.com"),
    ];

    db.insert(complex).values(authors).execute();

    let posts = vec![
        InsertPost::new("Alice's First Post", true)
            .with_content("Content by Alice")
            .with_author_id(id1),
        InsertPost::new("Bob's Adventure", true)
            .with_content("Travel blog by Bob")
            .with_author_id(id2),
        InsertPost::new("Alice's Second Post", true)
            .with_content("More content by Alice")
            .with_author_id(id1),
    ];

    db.insert(post).values(posts).execute();

    // Auto-FK join: .join(post) auto-derives ON complex.id = post.author_id
    let join_results: Vec<AuthorPostResult> = db
        .select(AuthorPostResult::default())
        .from(complex)
        .join(post)
        .order_by((asc(complex.name), asc(post.title)))
        .all();

    // Should have 3 results (Alice: 2 posts, Bob: 1 post) - Charlie excluded
    assert_eq!(join_results.len(), 3);

    assert_eq!(join_results[0].author_name, "alice");
    assert_eq!(join_results[0].post_title, "Alice's First Post");

    assert_eq!(join_results[1].author_name, "alice");
    assert_eq!(join_results[1].post_title, "Alice's Second Post");

    assert_eq!(join_results[2].author_name, "bob");
    assert_eq!(join_results[2].post_title, "Bob's Adventure");

    // Also test auto-FK with inner_join variant
    let inner_results: Vec<AuthorPostResult> = db
        .select(AuthorPostResult::default())
        .from(complex)
        .inner_join(post)
        .r#where(eq(complex.name, "alice"))
        .all();

    assert_eq!(inner_results.len(), 2);
    inner_results.iter().for_each(|r| {
        assert_eq!(r.author_name, "alice");
    });
}

#[drizzle::test]
fn many_to_many_join(db: &mut TestDb<FullBlogSchema>) {
    let FullBlogSchema {
        category,
        post,
        post_category,
        ..
    } = schema;

    // Generate post IDs based on feature flag
    #[cfg(not(feature = "uuid"))]
    let (post_id1, post_id2, post_id3) = (1, 2, 3);
    #[cfg(feature = "uuid")]
    let [post_id1, post_id2, post_id3]: [Uuid; 3] = array::from_fn(|_| Uuid::new_v4());

    // Insert test data: posts and categories with many-to-many relationship
    #[cfg(not(feature = "uuid"))]
    let posts = vec![
        InsertPost::new("Tech Tutorial", true).with_content("Learn programming"),
        InsertPost::new("Life Hacks", true).with_content("Productivity tips"),
        InsertPost::new("Draft Post", false).with_content("Not published yet"),
    ];
    #[cfg(feature = "uuid")]
    let posts = vec![
        InsertPost::new("Tech Tutorial", true)
            .with_id(post_id1)
            .with_content("Learn programming"),
        InsertPost::new("Life Hacks", true)
            .with_id(post_id2)
            .with_content("Productivity tips"),
        InsertPost::new("Draft Post", false)
            .with_id(post_id3)
            .with_content("Not published yet"),
    ];

    let post_result = db.insert(post).values(posts).execute();
    assert_eq!(post_result, 3);

    let categories = vec![
        InsertCategory::new("Technology").with_description("Tech related posts"),
        InsertCategory::new("Lifestyle").with_description("Life tips and tricks"),
        InsertCategory::new("Tutorial").with_description("How-to guides"),
    ];

    let category_result = db.insert(category).values(categories).execute();
    assert_eq!(category_result, 3);

    // Create many-to-many relationships (post_id1 -> Tech Tutorial, post_id2 -> Life Hacks, post_id3 -> Draft Post)
    let post_categories = vec![
        InsertPostCategory::new(post_id1, 1), // Tech Tutorial -> Technology
        InsertPostCategory::new(post_id1, 3), // Tech Tutorial -> Tutorial
        InsertPostCategory::new(post_id2, 2), // Life Hacks -> Lifestyle
        InsertPostCategory::new(post_id3, 1), // Draft Post -> Technology
    ];

    let junction_result = db.insert(post_category).values(post_categories).execute();
    assert_eq!(junction_result, 4);

    // Test many-to-many join: posts with their categories
    let join_smt = db
        .select(PostCategoryResult::default())
        .from(post)
        .join((post_category, eq(post.id, post_category.post_id)))
        .join((category, eq(post_category.category_id, category.id)))
        .order_by((asc(post.title), asc(category.name)));

    let join_results: Vec<PostCategoryResult> = join_smt.all();

    // Should have 4 results (each post-category relationship)
    assert_eq!(join_results.len(), 4);

    // Verify Draft Post -> Technology
    assert_eq!(join_results[0].post_title, "Draft Post");
    assert_eq!(join_results[0].category_name, "Technology");
    assert_eq!(
        join_results[0].category_description,
        Some("Tech related posts".to_string())
    );

    // Verify Life Hacks -> Lifestyle
    assert_eq!(join_results[1].post_title, "Life Hacks");
    assert_eq!(join_results[1].category_name, "Lifestyle");
    assert_eq!(
        join_results[1].category_description,
        Some("Life tips and tricks".to_string())
    );

    // Verify Tech Tutorial -> Technology
    assert_eq!(join_results[2].post_title, "Tech Tutorial");
    assert_eq!(join_results[2].category_name, "Technology");

    // Verify Tech Tutorial -> Tutorial
    assert_eq!(join_results[3].post_title, "Tech Tutorial");
    assert_eq!(join_results[3].category_name, "Tutorial");

    // Test filtering: only published posts
    let published_results: Vec<PostCategoryResult> = db
        .select(PostCategoryResult::default())
        .from(post)
        .join((post_category, eq(post.id, post_category.post_id)))
        .join((category, eq(post_category.category_id, category.id)))
        .r#where(eq(post.published, true))
        .order_by((asc(post.title), asc(category.name)))
        .all();

    // Should exclude Draft Post (published = false)
    assert_eq!(published_results.len(), 3);

    // Verify no draft posts in results
    published_results.iter().for_each(|result| {
        assert_ne!(result.post_title, "Draft Post");
    });
}

#[drizzle::test]
fn chained_fk_join(db: &mut TestDb<FullBlogSchema>) {
    let FullBlogSchema {
        post,
        category,
        post_category,
        ..
    } = schema;

    #[cfg(not(feature = "uuid"))]
    let (post_id1, post_id2) = (1, 2);
    #[cfg(feature = "uuid")]
    let [post_id1, post_id2]: [Uuid; 2] = array::from_fn(|_| Uuid::new_v4());

    // Insert posts
    #[cfg(not(feature = "uuid"))]
    let posts = vec![
        InsertPost::new("Rust Guide", true).with_content("Learn Rust"),
        InsertPost::new("Go Guide", true).with_content("Learn Go"),
    ];
    #[cfg(feature = "uuid")]
    let posts = vec![
        InsertPost::new("Rust Guide", true)
            .with_id(post_id1)
            .with_content("Learn Rust"),
        InsertPost::new("Go Guide", true)
            .with_id(post_id2)
            .with_content("Learn Go"),
    ];
    db.insert(post).values(posts).execute();

    // Insert categories
    let categories = vec![
        InsertCategory::new("Programming").with_description("Programming posts"),
        InsertCategory::new("Tutorial").with_description("How-to guides"),
    ];
    db.insert(category).values(categories).execute();

    // Insert post-category links (Rust Guide -> cat 1 & 2, Go Guide -> cat 1)
    let links = vec![
        InsertPostCategory::new(post_id1, 1),
        InsertPostCategory::new(post_id1, 2),
        InsertPostCategory::new(post_id2, 1),
    ];
    db.insert(post_category).values(links).execute();

    // Chained auto-FK: post -> post_category (forward FK) -> category (reverse FK)
    let results: Vec<PostCategoryResult> = db
        .select(PostCategoryResult::default())
        .from(post)
        .join(post_category)
        .join(category)
        .order_by((asc(post.title), asc(category.name)))
        .all();

    // Go Guide -> Programming = 1 row
    // Rust Guide -> Programming, Tutorial = 2 rows
    // Total = 3
    assert_eq!(results.len(), 3);

    assert_eq!(results[0].post_title, "Go Guide");
    assert_eq!(results[0].category_name, "Programming");
    assert_eq!(
        results[0].category_description,
        Some("Programming posts".to_string())
    );

    assert_eq!(results[1].post_title, "Rust Guide");
    assert_eq!(results[1].category_name, "Programming");

    assert_eq!(results[2].post_title, "Rust Guide");
    assert_eq!(results[2].category_name, "Tutorial");
    assert_eq!(
        results[2].category_description,
        Some("How-to guides".to_string())
    );
}

#[SQLiteTable(NAME = "natural_left")]
struct NaturalLeft {
    key: i32,
    left_value: String,
}

#[SQLiteTable(NAME = "natural_right")]
struct NaturalRight {
    key: i32,
    right_value: String,
}

#[derive(SQLiteSchema)]
struct NaturalSchema {
    natural_left: NaturalLeft,
    natural_right: NaturalRight,
}

#[drizzle::test]
fn natural_join_matches_columns_by_name(db: &mut TestDb<NaturalSchema>) {
    let NaturalSchema {
        natural_left,
        natural_right,
    } = schema;

    db.insert(natural_left)
        .values([
            InsertNaturalLeft::new(1, "a"),
            InsertNaturalLeft::new(2, "b"),
        ])
        .execute();
    db.insert(natural_right)
        .values([
            InsertNaturalRight::new(2, "x"),
            InsertNaturalRight::new(3, "y"),
        ])
        .execute();

    // A NATURAL join takes no ON condition; SQLite rejects one.
    let query = db
        .select((natural_left.left_value, natural_right.right_value))
        .from(natural_left)
        .join(natural(natural_right));
    assert_eq!(
        query.to_sql().sql(),
        r#"SELECT "natural_left"."left_value", "natural_right"."right_value" FROM "natural_left" NATURAL JOIN "natural_right""#
    );
    let rows: Vec<(String, String)> = query.all();
    assert_eq!(rows, [("b".to_string(), "x".to_string())]);

    // Every left row survives a NATURAL LEFT JOIN.
    let left_rows: Vec<String> = db
        .select(natural_left.left_value)
        .from(natural_left)
        .left_join(natural(natural_right))
        .order_by([asc(natural_left.left_value)])
        .all();
    assert_eq!(left_rows, ["a", "b"]);
}

#[SQLiteTable(NAME = "join_renamed_teams")]
struct JoinRenamedTeam {
    #[column(PRIMARY, NAME = "team_key")]
    id: i32,
    name: String,
}

#[SQLiteTable(NAME = "join_renamed_members")]
struct JoinRenamedMember {
    #[column(PRIMARY)]
    id: i32,
    #[column(REFERENCES = JoinRenamedTeam::id)]
    team_id: i32,
    name: String,
}

#[derive(SQLiteSchema)]
struct JoinRenamedSchema {
    teams: JoinRenamedTeam,
    members: JoinRenamedMember,
}

#[derive(Debug, SQLiteFromRow, Default)]
struct MemberTeam {
    #[column(JoinRenamedMember::name)]
    member: String,
    #[column(JoinRenamedTeam::name)]
    team: String,
}

/// `.join(teams)` derives its ON clause from the foreign key, on the
/// referenced column's declared name `team_key`.
#[drizzle::test]
fn auto_fk_join_uses_declared_column_names(db: &mut TestDb<JoinRenamedSchema>) {
    let JoinRenamedSchema { teams, members } = schema;
    db.insert(teams)
        .value(InsertJoinRenamedTeam::new("Core").with_id(7))
        .execute();
    db.insert(members)
        .value(InsertJoinRenamedMember::new(7, "Ada").with_id(1))
        .execute();

    let rows: Vec<MemberTeam> = db
        .select(MemberTeam::default())
        .from(members)
        .join(teams)
        .all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].member, "Ada");
    assert_eq!(rows[0].team, "Core");
}

/// `.join(table)` works from either side of a single key: here members hold
/// the key, and the join starts from teams.
#[drizzle::test]
fn auto_fk_join_works_from_the_referenced_table(db: &mut TestDb<JoinRenamedSchema>) {
    let JoinRenamedSchema { teams, members } = schema;
    db.insert(teams)
        .value(InsertJoinRenamedTeam::new("Core").with_id(7))
        .execute();
    db.insert(members)
        .value(InsertJoinRenamedMember::new(7, "Ada").with_id(1))
        .execute();

    let rows: Vec<MemberTeam> = db
        .select(MemberTeam::default())
        .from(teams)
        .join(members)
        .all();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].member, "Ada");
}

#[SQLiteTable(NAME = "mutual_users")]
struct MutualUser {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    #[column(REFERENCES = MutualTeam::id)]
    current_team_id: Option<i32>,
}

#[SQLiteTable(NAME = "mutual_teams")]
struct MutualTeam {
    #[column(PRIMARY)]
    id: i32,
    name: String,
    #[column(REFERENCES = MutualUser::id)]
    owner_id: Option<i32>,
}

#[derive(SQLiteSchema)]
struct MutualSchema {
    users: MutualUser,
    teams: MutualTeam,
}

/// Two tables with keys to each other compile and join; with two keys
/// between them, the join names its condition.
#[drizzle::test]
fn tables_with_keys_to_each_other_join(db: &mut TestDb<MutualSchema>) {
    let MutualSchema { users, teams } = schema;
    db.insert(users)
        .value(InsertMutualUser::new("Ada").with_id(1))
        .execute();
    db.insert(teams)
        .value(InsertMutualTeam::new("Core").with_id(7).with_owner_id(1))
        .execute();
    db.update(users)
        .set(UpdateMutualUser::default().with_current_team_id(7))
        .r#where(eq(users.id, 1))
        .execute();

    let owners: Vec<(String, String)> = db
        .select((teams.name, users.name))
        .from(teams)
        .join((users, eq(users.id, teams.owner_id)))
        .all();
    assert_eq!(owners, [("Core".to_string(), "Ada".to_string())]);
}

#[SQLiteTable(NAME = "join_composite_parents")]
struct JoinCompositeParent {
    #[column(PRIMARY)]
    region: i32,
    #[column(PRIMARY)]
    code: i32,
    name: String,
}

#[SQLiteTable(
    NAME = "join_composite_children",
    FOREIGN_KEY(
        columns(parent_region, parent_code),
        references(JoinCompositeParent, region, code)
    )
)]
struct JoinCompositeChild {
    #[column(PRIMARY)]
    id: i32,
    parent_region: i32,
    parent_code: i32,
    label: String,
}

#[derive(SQLiteSchema)]
struct JoinCompositeSchema {
    parents: JoinCompositeParent,
    children: JoinCompositeChild,
}

/// A bare join on a composite key matches each column to its own partner in
/// both directions. Region and code differ, so a swapped pair would match
/// nothing.
#[drizzle::test]
fn auto_fk_join_on_a_composite_key_pairs_each_column(db: &mut TestDb<JoinCompositeSchema>) {
    let JoinCompositeSchema { parents, children } = schema;
    db.insert(parents)
        .value(InsertJoinCompositeParent::new(1, 2, "north"))
        .execute();
    db.insert(children)
        .value(InsertJoinCompositeChild::new(1, 2, "first").with_id(10))
        .execute();

    let from_child: Vec<(String, String)> = db
        .select((children.label, parents.name))
        .from(children)
        .join(parents)
        .all();
    let from_parent: Vec<(String, String)> = db
        .select((children.label, parents.name))
        .from(parents)
        .join(children)
        .all();
    let expected = [("first".to_string(), "north".to_string())];
    assert_eq!(from_child, expected);
    assert_eq!(from_parent, expected);

    let sql = db
        .select(parents.name)
        .from(parents)
        .join(children)
        .to_sql()
        .sql();
    assert!(
        sql.ends_with(
            r#"JOIN "join_composite_children" ON "join_composite_children"."parent_region" = "join_composite_parents"."region" AND "join_composite_children"."parent_code" = "join_composite_parents"."code""#
        ),
        "{sql}"
    );
}

#[SQLiteTable(NAME = "probe_owners")]
struct ProbeOwner {
    #[column(primary)]
    id: i32,
    name: String,
}

// The nullable column comes first, so a matched row can lead with NULL.
#[SQLiteTable(NAME = "probe_notes")]
struct ProbeNote {
    note: Option<String>,
    owner_id: i32,
}

#[derive(SQLiteSchema)]
struct ProbeSchema {
    probe_owner: ProbeOwner,
    probe_note: ProbeNote,
}

#[drizzle::test]
fn left_join_matched_row_with_null_first_column(db: &mut TestDb<ProbeSchema>) {
    let ProbeSchema {
        probe_owner,
        probe_note,
    } = schema;

    db.insert(probe_owner)
        .values([InsertProbeOwner::new("a"), InsertProbeOwner::new("b")])
        .execute();
    db.insert(probe_note)
        .values([InsertProbeNote::new(1)])
        .execute();

    let rows: Vec<(SelectProbeOwner, Option<SelectProbeNote>)> = db
        .select(())
        .from(probe_owner)
        .left_join((probe_note, eq(probe_note.owner_id, probe_owner.id)))
        .order_by([asc(probe_owner.id)])
        .all();

    assert_eq!(rows.len(), 2);
    let note = rows[0].1.as_ref().expect("owner 1 has a note row");
    assert_eq!(note.note, None);
    assert_eq!(note.owner_id, 1);
    assert!(rows[1].1.is_none());
}
