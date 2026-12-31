#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

use crate::common::seed::Param;
use drizzle::sqlite::prelude::*;

fn param(value: SQLiteValue<'static>) -> Param {
    match value {
        SQLiteValue::Integer(value) => Param::Integer(i128::from(value)),
        SQLiteValue::Text(value) => Param::Text(value.into_owned()),
        other => Param::Other(format!("{other:?}")),
    }
}

crate::common::seed::shared_seed_suite!(sqlite, SQLiteTable, SQLiteSchema, param);

/// Seeds column shapes that used to produce values the column could not
/// hold, executes the statements, and reads the rows back through the typed
/// models.
mod executed {
    use drizzle::sqlite::prelude::*;
    use drizzle::sqlite::values::SQLiteValue;
    use drizzle_seed::SeedConfig;

    #[derive(SQLiteEnum, Default, Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SeedRole {
        #[default]
        Guest,
        Member,
        Admin,
    }

    #[derive(SQLiteEnum, Default, Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SeedStatus {
        Suspended = -1,
        #[default]
        Inactive = 3,
        Active,
    }

    #[SQLiteTable(NAME = "seed_typed", STRICT)]
    pub struct SeedTyped {
        #[column(PRIMARY)]
        pub id: i64,
        #[column(UNIQUE)]
        pub username: String,
        #[column(ENUM)]
        pub role: SeedRole,
        #[column(integer, ENUM)]
        pub status: SeedStatus,
        pub position: i64,
        pub email_count: i64,
        pub hotel_id: i64,
        pub is_active: bool,
    }

    #[derive(SQLiteSchema)]
    pub struct SeedTypedSchema {
        pub typed: SeedTyped,
    }

    #[SQLiteTable(NAME = "seed_member")]
    pub struct SeedMember {
        #[column(PRIMARY)]
        pub id: i64,
        pub name: String,
    }

    #[SQLiteTable(NAME = "seed_group")]
    pub struct SeedGroup {
        #[column(PRIMARY)]
        pub id: i64,
        pub title: String,
    }

    #[SQLiteTable(NAME = "seed_membership")]
    pub struct SeedMembership {
        #[column(PRIMARY, REFERENCES = SeedMember::id)]
        pub member_id: i64,
        #[column(PRIMARY, REFERENCES = SeedGroup::id)]
        pub group_id: i64,
    }

    #[derive(SQLiteSchema)]
    pub struct SeedMembershipSchema {
        pub member: SeedMember,
        pub group: SeedGroup,
        pub membership: SeedMembership,
    }

    #[drizzle::test]
    fn join_table_rows_never_repeat_the_composite_key(db: &mut TestDb<SeedMembershipSchema>) {
        let SeedMembershipSchema {
            member,
            group,
            membership,
        } = schema;
        // 2 per member and 5 per group map rows 0 and 1 to the same pair.
        for statement in SeedConfig::sqlite(&schema)
            .count(&member, 10)
            .count(&group, 10)
            .relation(&member, &membership, 2)
            .relation(&group, &membership, 5)
            .generate()
        {
            db.execute(statement);
        }

        let rows: Vec<SelectSeedMembership> = db.select(()).from(membership).all();
        let mut pairs: Vec<(i64, i64)> = rows
            .iter()
            .map(|row| (row.member_id, row.group_id))
            .collect();
        assert!(!pairs.is_empty() && pairs.len() < 50);
        pairs.sort_unstable();
        pairs.dedup();
        assert_eq!(pairs.len(), rows.len());
    }

    /// Each foreign key picks its parent independently, so a junction
    /// table gets as many distinct pairs as were asked for (up to the
    /// product of the parent counts), not one per parent.
    #[drizzle::test]
    fn join_table_gets_the_requested_number_of_distinct_pairs(
        db: &mut TestDb<SeedMembershipSchema>,
    ) {
        let SeedMembershipSchema {
            member,
            group,
            membership,
        } = schema;
        for statement in SeedConfig::sqlite(&schema)
            .count(&member, 5)
            .count(&group, 5)
            .count(&membership, 20)
            .generate()
        {
            db.execute(statement);
        }

        let rows: Vec<SelectSeedMembership> = db.select(()).from(membership).all();
        assert_eq!(rows.len(), 20);
        let mut pairs: Vec<(i64, i64)> = rows
            .iter()
            .map(|row| (row.member_id, row.group_id))
            .collect();
        pairs.sort_unstable();
        pairs.dedup();
        assert_eq!(pairs.len(), 20);
    }

    #[drizzle::test]
    fn seeded_rows_insert_and_decode(db: &mut TestDb<SeedTypedSchema>) {
        let SeedTypedSchema { typed } = schema;
        for statement in SeedConfig::sqlite(&schema)
            .seed(3)
            .count(&typed, 200)
            .generate()
        {
            db.execute(statement);
        }

        let rows: Vec<SelectSeedTyped> = db.select(()).from(typed).all();
        assert_eq!(rows.len(), 200);
        let mut usernames: Vec<&str> = rows.iter().map(|row| row.username.as_str()).collect();
        usernames.sort_unstable();
        usernames.dedup();
        assert_eq!(usernames.len(), 200, "UNIQUE username values repeat");
        // Every enum variant shows up across 200 rows.
        for role in [SeedRole::Guest, SeedRole::Member, SeedRole::Admin] {
            assert!(
                rows.iter().any(|row| row.role == role),
                "{role:?} never seeded"
            );
        }
        for status in [
            SeedStatus::Suspended,
            SeedStatus::Inactive,
            SeedStatus::Active,
        ] {
            assert!(
                rows.iter().any(|row| row.status == status),
                "{status:?} never seeded"
            );
        }
    }
    /// The same tables as `SeedTypedSchema` and `SeedMembershipSchema`,
    /// described at runtime instead of with the macros.
    fn runtime_schema() -> drizzle_seed::schema::Schema {
        use drizzle_seed::schema::{Column, Schema, Table};
        Schema::sqlite()
            .table(
                Table::new("seed_typed")
                    .column(Column::new("id", "INTEGER").primary_key())
                    .column(Column::new("username", "TEXT").not_null().unique())
                    .column(
                        Column::new("role", "TEXT")
                            .not_null()
                            .enum_values(["Guest", "Member", "Admin"]),
                    )
                    .column(Column::new("status", "INTEGER").not_null())
                    .column(Column::new("position", "INTEGER").not_null())
                    .column(Column::new("email_count", "INTEGER").not_null())
                    .column(Column::new("hotel_id", "INTEGER").not_null())
                    .column(Column::new("is_active", "INTEGER").not_null()),
            )
            .table(
                Table::new("seed_member")
                    .column(Column::new("id", "INTEGER").primary_key())
                    .column(Column::new("name", "TEXT").not_null()),
            )
            .table(
                Table::new("seed_group")
                    .column(Column::new("id", "INTEGER").primary_key())
                    .column(Column::new("title", "TEXT").not_null()),
            )
            .table(
                Table::new("seed_membership")
                    .column(
                        Column::new("member_id", "INTEGER")
                            .not_null()
                            .references("seed_member", "id"),
                    )
                    .column(
                        Column::new("group_id", "INTEGER")
                            .not_null()
                            .references("seed_group", "id"),
                    )
                    .primary_key(["member_id", "group_id"]),
            )
    }

    #[derive(SQLiteSchema)]
    pub struct SeedRuntimeMirror {
        pub typed: SeedTyped,
        pub member: SeedMember,
        pub group: SeedGroup,
        pub membership: SeedMembership,
    }

    #[test]
    fn runtime_schema_and_names_match_the_macro_schema() {
        use drizzle_seed::generators;

        let schema = SeedRuntimeMirror::new();
        let typed: Vec<(String, Vec<SQLiteValue<'static>>)> = SeedConfig::sqlite(&schema)
            .seed(9)
            .count(&schema.typed, 30)
            .count(&schema.member, 6)
            .count(&schema.group, 4)
            .relation(&schema.member, &schema.membership, 2)
            .generator(&schema.typed.status, generators::one_of([-1, 3, 4]))
            .generate()
            .map(|statement| statement.build())
            .collect();

        let runtime = runtime_schema();
        let named: Vec<(String, Vec<SQLiteValue<'static>>)> = SeedConfig::sqlite(&runtime)
            .seed(9)
            .count_by_name("seed_typed", 30)
            .count_by_name("seed_member", 6)
            .count_by_name("seed_group", 4)
            .relation_by_name("seed_member", "seed_membership", 2)
            .generator_by_name("seed_typed", "status", generators::one_of([-1, 3, 4]))
            .generate()
            .map(|statement| statement.build())
            .collect();

        assert!(!typed.is_empty());
        assert_eq!(typed, named);
    }

    #[drizzle::test]
    fn runtime_schema_rows_insert_and_decode(db: &mut TestDb<SeedRuntimeMirror>) {
        let runtime = runtime_schema();
        for statement in SeedConfig::sqlite(&runtime)
            .seed(4)
            .count_by_name("seed_typed", 50)
            .skip_by_name("seed_membership")
            .kind_by_name("seed_group", "title", drizzle_seed::GeneratorKind::Title)
            .generator_by_name(
                "seed_typed",
                "status",
                drizzle_seed::generators::one_of([-1, 3, 4]),
            )
            .generate()
        {
            db.execute(statement);
        }

        let rows: Vec<SelectSeedTyped> = db.select(()).from(schema.typed).all();
        assert_eq!(rows.len(), 50);
        for role in [SeedRole::Guest, SeedRole::Member, SeedRole::Admin] {
            assert!(
                rows.iter().any(|row| row.role == role),
                "{role:?} never seeded"
            );
        }
        let groups: Vec<SelectSeedGroup> = db.select(()).from(schema.group).all();
        assert_eq!(groups.len(), 10);
        assert!(
            groups
                .iter()
                .all(|group| group.title.chars().next().is_some_and(char::is_uppercase))
        );
        let memberships: Vec<SelectSeedMembership> = db.select(()).from(schema.membership).all();
        assert!(memberships.is_empty(), "skipped table was seeded");
    }

    #[test]
    fn unknown_names_are_reported_with_the_known_ones() {
        use drizzle_seed::SeedError;

        let runtime = runtime_schema();
        let error = SeedConfig::sqlite(&runtime)
            .count_by_name("seed_typo", 3)
            .try_generate()
            .find_map(Result::err)
            .unwrap();
        assert!(
            matches!(&error, SeedError::UnknownTable { table, known }
                if table == "seed_typo" && known.contains(&"seed_member".to_string())),
            "{error:?}"
        );
        assert!(error.to_string().contains("seed_member"), "{error}");

        let error = SeedConfig::sqlite(&runtime)
            .generator_by_name(
                "seed_member",
                "nmae",
                drizzle_seed::generators::constant("x"),
            )
            .try_generate_rows()
            .unwrap_err();
        assert!(
            matches!(&error, SeedError::UnknownColumn { column, known, .. }
                if column == "nmae" && known == &["id", "name"]),
            "{error:?}"
        );

        let error = SeedConfig::sqlite(&runtime)
            .relation_by_name("seed_group", "seed_member", 2)
            .reset_plan()
            .unwrap_err();
        assert!(
            matches!(&error, SeedError::NotRelated { parent, child }
                if parent == "seed_group" && child == "seed_member"),
            "{error:?}"
        );

        // Names work on macro schemas too.
        let schema = SeedRuntimeMirror::new();
        assert!(
            SeedConfig::sqlite(&schema)
                .count_by_name("seed_member", 2)
                .try_generate()
                .all(|statement| statement.is_ok())
        );
    }
    /// The snapshot of a macro schema gives the same seed as the macro
    /// schema itself (enum columns aside: SQLite stores no enum variants,
    /// so both sides use the same generator for them).
    #[test]
    fn snapshot_schema_matches_the_macro_schema() {
        use drizzle::migrations::Schema as _;
        use drizzle_seed::schema::Schema;
        use drizzle_seed::{Sqlite, generators};

        fn configure<S: drizzle::core::SQLSchemaImpl>(schema: &S) -> SeedConfig<'_, Sqlite, S> {
            SeedConfig::sqlite(schema)
                .seed(21)
                .count_by_name("seed_typed", 25)
                .count_by_name("seed_member", 5)
                .relation_by_name("seed_member", "seed_membership", 3)
                .generator_by_name("seed_typed", "role", generators::one_of(["Guest", "Admin"]))
                .generator_by_name("seed_typed", "status", generators::one_of([-1, 3, 4]))
        }

        let macro_schema = SeedRuntimeMirror::new();
        let from_snapshot = Schema::from_snapshot(&macro_schema.to_snapshot()).unwrap();
        let build = |statements: Vec<drizzle_seed::SQLiteSeedStatement>| {
            statements
                .iter()
                .map(|statement| statement.build())
                .collect::<Vec<_>>()
        };
        let expected = build(configure(&macro_schema).generate().collect());
        assert!(!expected.is_empty());
        assert_eq!(
            build(configure(&from_snapshot).generate().collect()),
            expected
        );
    }

    const LIVE_TABLES: &str = r"
        CREATE TABLE live_authors (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            handle TEXT NOT NULL UNIQUE,
            status TEXT NOT NULL,
            bio TEXT,
            score REAL NOT NULL DEFAULT 0,
            avatar BLOB,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE live_posts (
            id INTEGER PRIMARY KEY,
            author_id INTEGER NOT NULL REFERENCES live_authors(id),
            slug TEXT NOT NULL,
            title TEXT NOT NULL,
            rating REAL,
            body TEXT
        );
        CREATE UNIQUE INDEX live_posts_author_slug ON live_posts (author_id, slug);
        CREATE TABLE live_tags (
            post_id INTEGER NOT NULL REFERENCES live_posts(id),
            tag TEXT NOT NULL,
            PRIMARY KEY (post_id, tag)
        );
    ";

    #[derive(SQLiteFromRow)]
    struct Text(String);

    /// Every row of `table`, as one comparable string.
    fn fingerprint_sql(table: &str, columns: &[&str]) -> String {
        let row = columns
            .iter()
            .map(|column| format!("quote({column})"))
            .collect::<Vec<_>>()
            .join(" || ',' || ");
        format!("SELECT group_concat(r, '|') FROM (SELECT {row} AS r FROM {table} ORDER BY 1)")
    }

    /// A database that is not described in Rust at all: introspect it,
    /// seed it, and check the inline script inserts exactly what the bound
    /// statements do.
    #[drizzle::test]
    fn introspected_database_seeds_with_bound_and_inline_values(db: &mut TestDb<SeedTypedSchema>) {
        use drizzle_seed::schema::Schema;

        for statement in LIVE_TABLES.split(';').filter(|s| !s.trim().is_empty()) {
            db.execute(SQL::raw(statement));
        }
        // Turso only parses generated columns behind an experimental flag.
        let generated = !cfg!(feature = "turso");
        if generated {
            db.execute(SQL::raw(
                "ALTER TABLE live_authors ADD COLUMN handle_length INTEGER \
                 GENERATED ALWAYS AS (length(handle)) VIRTUAL",
            ));
        }
        let snapshot = result!(db.introspect()).expect("introspect");
        let schema = Schema::from_snapshot(&snapshot)
            .unwrap()
            .retain(|table| table.name().starts_with("live_"));
        assert_eq!(schema.tables().len(), 3);

        let config = SeedConfig::sqlite(&schema)
            .seed(5)
            .count_by_name("live_authors", 12)
            .relation_by_name("live_authors", "live_posts", 3)
            .relation_by_name("live_posts", "live_tags", 2);
        let tables: [(&str, &[&str]); 3] = [
            (
                "live_authors",
                if generated {
                    &[
                        "id",
                        "handle",
                        "status",
                        "bio",
                        "score",
                        "avatar",
                        "handle_length",
                    ]
                } else {
                    &["id", "handle", "status", "bio", "score", "avatar"]
                },
            ),
            (
                "live_posts",
                &["id", "author_id", "slug", "title", "rating", "body"],
            ),
            ("live_tags", &["post_id", "tag"]),
        ];

        for statement in config.generate() {
            db.execute(statement);
        }
        let mut bound = Vec::new();
        for (table, columns) in tables {
            let Text(rows) = db
                .get(SQL::raw(fingerprint_sql(table, columns)))
                .expect("a row");
            bound.push(rows);
        }

        for statement in config.reset_plan().unwrap() {
            db.execute(statement);
        }
        let script = config.try_generate_script().unwrap();
        for statement in config.generate() {
            let inline = statement.inline_sql().unwrap();
            assert!(script.contains(&inline));
            db.execute(SQL::raw(inline));
        }
        let mut inline = Vec::new();
        for (table, columns) in tables {
            let Text(rows) = db
                .get(SQL::raw(fingerprint_sql(table, columns)))
                .expect("a row");
            inline.push(rows);
        }
        assert_eq!(inline, bound);
    }
    #[SQLiteTable(NAME = "seed_defaults")]
    pub struct SeedDefaults {
        #[column(PRIMARY)]
        pub id: i64,
        #[column(DEFAULT = 7)]
        pub score: i64,
        pub name: String,
    }

    #[derive(SQLiteSchema)]
    pub struct SeedDefaultsSchema {
        pub defaults: SeedDefaults,
    }

    /// SQLite has no `DEFAULT` keyword inside `VALUES`, so a column that
    /// takes its default is left out of the INSERT instead.
    #[drizzle::test]
    fn columns_with_defaults_take_them(db: &mut TestDb<SeedDefaultsSchema>) {
        let SeedDefaultsSchema { defaults } = schema;
        for statement in SeedConfig::sqlite(&schema).count(&defaults, 5).generate() {
            assert!(!statement.sql().contains("DEFAULT"), "{}", statement.sql());
            db.execute(statement);
        }

        let rows: Vec<SelectSeedDefaults> = db.select(()).from(defaults).all();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|row| row.score == 7));
    }
}
