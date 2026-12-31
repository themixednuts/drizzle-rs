//! MySQL migration regressions that only show on a real server: generated
//! DDL must be accepted, and a database created by `db.create()`, by a
//! generated migration or by `push` must need no further push.

use drizzle::core::SQL;
use drizzle::migrations::mysql::MySQLCatalogDefaults;
use drizzle::migrations::{
    DiffOptions, RenameHints, Schema as MigrationSchema, Snapshot, diff_with,
};
use drizzle::mysql::prelude::*;

#[MySQLTable(NAME = "mysql_regress_parents")]
pub struct RegressParents {
    #[column(PRIMARY, AUTO_INCREMENT)]
    pub id: u64,
}

#[MySQLTable(NAME = "mysql_regress_defaults")]
pub struct RegressDefaults {
    #[column(PRIMARY, AUTO_INCREMENT)]
    pub id: u64,
    #[column(TEXT, DEFAULT = "hello")]
    pub body: String,
    #[cfg(feature = "serde")]
    #[column(JSON, DEFAULT = "[]")]
    pub payload: String,
    #[column(VARCHAR(36), DEFAULT = UUID())]
    pub token: String,
    #[column(BLOB, DEFAULT = b"ab")]
    pub bytes: Vec<u8>,
    #[column(DEFAULT = -1)]
    pub negative: i32,
    #[column(DEFAULT = true)]
    pub flag: bool,
    #[column(DEFAULT = 1.5)]
    pub ratio: f64,
    #[column(VARCHAR(20), DEFAULT = "it's")]
    pub quoted: String,
    #[column(VARCHAR(20), DEFAULT = "back\\slash")]
    pub backslash: String,
    #[column(VARCHAR(20), DEFAULT = "null")]
    pub null_text: String,
    #[column(VARCHAR(20), DEFAULT = "now()")]
    pub now_text: String,
    #[column(VARCHAR(20), DEFAULT = "(none)")]
    pub parens: String,
    #[column(TIMESTAMP, DEFAULT = CURRENT_TIMESTAMP, ON_UPDATE = "CURRENT_TIMESTAMP")]
    pub updated_at: String,
    #[column(VARCHAR(255), UNIQUE)]
    pub email: String,
    #[column(CHECK = "low < high")]
    pub low: i32,
    pub high: i32,
    #[column(generated(STORED, "low * 2"))]
    pub doubled: i64,
    #[column(REFERENCES = RegressParents::id, ON_DELETE = CASCADE)]
    pub parent_id: u64,
}

#[MySQLTable(NAME = "mysql_regress_latin", DEFAULT_CHARSET = "latin1")]
pub struct RegressLatin {
    #[column(PRIMARY)]
    pub id: u64,
    #[column(VARCHAR(20))]
    pub name: String,
    #[column(VARCHAR(20), CHARSET = "ascii")]
    pub code: String,
}

#[MySQLIndex(using = "hash")]
pub struct MysqlRegressLatinNameIdx(RegressLatin::name);

/// The derived foreign-key name would be longer than 64 characters.
#[MySQLTable(NAME = "mysql_regress_organization_membership_invitations")]
pub struct RegressInvitations {
    #[column(PRIMARY, AUTO_INCREMENT)]
    pub id: u64,
    #[column(REFERENCES = RegressParents::id)]
    pub inviting_organization_parent_id: u64,
}

#[MySQLTable(NAME = "mysql_regress_codes")]
pub struct RegressCodes {
    #[column(PRIMARY)]
    pub tenant: u64,
    #[column(PRIMARY)]
    pub code: u64,
}

#[MySQLTable(
    NAME = "mysql_regress_code_pairs",
    FOREIGN_KEY(columns(tenant, first_code), references(RegressCodes, tenant, code)),
    FOREIGN_KEY(columns(tenant, second_code), references(RegressCodes, tenant, code))
)]
pub struct RegressCodePairs {
    #[column(PRIMARY)]
    pub id: u64,
    pub tenant: u64,
    pub first_code: u64,
    pub second_code: u64,
}

#[MySQLView(
    NAME = "mysql_regress_positive_lows",
    DEFINITION = "SELECT id, low FROM mysql_regress_defaults WHERE low > 0"
)]
pub struct RegressPositiveLows {
    pub id: u64,
    pub low: i32,
}

#[derive(MySQLSchema)]
pub struct RegressionSchema {
    pub parents: RegressParents,
    pub defaults: RegressDefaults,
    pub latin: RegressLatin,
    pub latin_name_idx: MysqlRegressLatinNameIdx,
    pub invitations: RegressInvitations,
    pub codes: RegressCodes,
    pub code_pairs: RegressCodePairs,
    pub positive_lows: RegressPositiveLows,
}

/// The statements a push of `desired` would run against `live`, planned the
/// way `push` plans them (with the live catalog defaults).
fn push_plan(
    live: Snapshot,
    desired: &impl MigrationSchema,
    [database, engine, charset, collation]: [String; 4],
) -> Vec<String> {
    let desired = desired.to_snapshot();
    let (Snapshot::MySQL(live), Snapshot::MySQL(wanted)) = (&live, &desired) else {
        panic!("MySQL snapshots expected");
    };
    let live = live
        .prepare_for_push(wanted, &database, &RenameHints::new())
        .expect("prepare the live snapshot for push");
    let defaults = MySQLCatalogDefaults::new()
        .engine(engine)
        .charset(charset)
        .collation(collation);
    diff_with(
        &Snapshot::MySQL(live),
        &desired,
        &DiffOptions::new().mysql_catalog_defaults(defaults),
    )
    .expect("plan push")
    .statements
}

const CATALOG_DEFAULTS: [&str; 4] = [
    "SELECT DATABASE()",
    "SELECT @@default_storage_engine",
    "SELECT DEFAULT_CHARACTER_SET_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = DATABASE()",
    "SELECT DEFAULT_COLLATION_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = DATABASE()",
];

#[MySQLTable(NAME = "mysql_push_renamed_new")]
pub struct PushRenamed {
    #[column(PRIMARY)]
    pub id: i32,
    #[column(VARCHAR(20))]
    pub full_name: String,
}

#[MySQLIndex(NAME = "mysql_push_renamed_idx")]
pub struct PushRenamedIdx(PushRenamed::full_name);

#[MySQLView(
    NAME = "mysql_push_renamed_view",
    DEFINITION = "SELECT id, full_name FROM mysql_push_renamed_new"
)]
pub struct PushRenamedView {
    pub id: i32,
    pub full_name: String,
}

#[derive(MySQLSchema)]
pub struct PushRenamedSchema {
    pub renamed: PushRenamed,
    pub view: PushRenamedView,
    pub renamed_idx: PushRenamedIdx,
}

#[derive(MySQLSchema)]
pub struct EmptySchema {}

/// The rename hints say what the live tables are called.
#[drizzle::test]
fn push_renames_with_hints(db: &mut TestDb<EmptySchema>) {
    const DROP: [&str; 3] = [
        "DROP VIEW IF EXISTS mysql_push_renamed_view",
        "DROP TABLE IF EXISTS mysql_push_renamed_old",
        "DROP TABLE IF EXISTS mysql_push_renamed_new",
    ];
    for statement in DROP.into_iter().chain([
        "CREATE TABLE mysql_push_renamed_old (id INT NOT NULL PRIMARY KEY, \
         name VARCHAR(20) NOT NULL, legacy INT, INDEX mysql_push_renamed_idx (name))",
        "CREATE VIEW mysql_push_renamed_view AS \
         SELECT id, name AS full_name FROM mysql_push_renamed_old",
        "INSERT INTO mysql_push_renamed_old VALUES (1, 'Ada', 7)",
    ]) {
        db.execute(SQL::raw(statement));
    }
    let desired = PushRenamedSchema::default();
    let hints = RenameHints::new()
        .rename_table("mysql_push_renamed_old", "mysql_push_renamed_new")
        .rename_column("mysql_push_renamed_new", "name", "full_name");

    let error = result!(db.push_with(&desired, &hints)).expect_err("a column with a value goes");
    assert!(
        error
            .to_string()
            .contains("column `mysql_push_renamed_old.legacy` holds 1 row(s)"),
        "{error}"
    );
    db.execute(SQL::raw("UPDATE mysql_push_renamed_old SET legacy = NULL"));
    result!(db.push_with(&desired, &hints))?;

    let rows: Vec<SelectPushRenamed> = db.select(()).from(desired.renamed).all();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id, rows[0].full_name.as_str()), (1, "Ada"));
    // MySQL leaves a view of a renamed table broken.
    let names: Vec<String> = db.select(desired.view.full_name).from(desired.view).all();
    assert_eq!(names, ["Ada"]);
    result!(db.push(&desired)).expect("nothing is left to do");

    // The hint has done its work: the old name is not the schema's now.
    db.execute(SQL::raw("CREATE TABLE mysql_push_renamed_old (id INT)"));
    result!(db.push_with(&desired, &hints))?;
    let others: Vec<i64> = db.all(SQL::raw("SELECT count(*) FROM mysql_push_renamed_old"));
    assert_eq!(others, [0]);
    for statement in DROP {
        db.execute(SQL::raw(statement));
    }
}

#[drizzle::test]
fn created_and_pushed_schemas_need_no_further_push(db: &mut TestDb<RegressionSchema>) {
    // The fixture ran `db.create()`: a column CHECK naming another column
    // only works as a table constraint, and constraint names must be the
    // ones push and generate use.
    let mut defaults = Vec::new();
    for query in CATALOG_DEFAULTS {
        let value: String = result!(db.get(SQL::raw(query)))
            .expect("read catalog defaults")
            .expect("a row");
        defaults.push(value);
    }
    let defaults: [String; 4] = defaults.try_into().expect("four catalog values");

    let live = result!(db.introspect()).expect("introspect created schema");
    let pending = push_plan(live, &schema, defaults.clone());
    assert!(pending.is_empty(), "push after create(): {pending:#?}");

    for statement in DROP_REGRESSION_SCHEMA {
        result!(db.execute(SQL::raw(statement))).expect("drop the created schema");
    }

    result!(db.push(&schema)).expect("push the regression schema");
    let live = result!(db.introspect()).expect("introspect pushed schema");
    let pending = push_plan(live, &schema, defaults);
    assert!(pending.is_empty(), "second push: {pending:#?}");
    result!(db.push(&schema)).expect("repeated push");

    for statement in DROP_REGRESSION_SCHEMA {
        result!(db.execute(SQL::raw(statement))).expect("drop the pushed schema");
    }
}

const DROP_REGRESSION_SCHEMA: [&str; 9] = [
    "DROP VIEW IF EXISTS `mysql_regress_positive_lows`",
    "SET FOREIGN_KEY_CHECKS = 0",
    "DROP TABLE IF EXISTS `mysql_regress_code_pairs`",
    "DROP TABLE IF EXISTS `mysql_regress_codes`",
    "DROP TABLE IF EXISTS `mysql_regress_organization_membership_invitations`",
    "DROP TABLE IF EXISTS `mysql_regress_latin`",
    "DROP TABLE IF EXISTS `mysql_regress_defaults`",
    "DROP TABLE IF EXISTS `mysql_regress_parents`",
    "SET FOREIGN_KEY_CHECKS = 1",
];

#[cfg(feature = "mysql-sync")]
mod sync {
    use super::*;
    use crate::common::helpers::mysql_sync_setup::{connect, drop_all, empty_database};
    use drizzle::Dialect;
    use drizzle::migrations::parser::SchemaParser;
    use drizzle::mysql::mysql_sync::Drizzle;
    use mysql::prelude::Queryable as _;

    /// `PRIMARY KEY (tenant, id)` does not lead with the AUTO_INCREMENT
    /// column, so its own index has to be part of CREATE TABLE.
    #[MySQLTable(NAME = "mysql_regress_tickets")]
    pub struct RegressTickets {
        #[column(PRIMARY)]
        pub tenant: u64,
        #[column(PRIMARY, AUTO_INCREMENT)]
        pub id: u64,
    }

    #[MySQLIndex]
    pub struct MysqlRegressTicketsId(RegressTickets::id);

    #[derive(MySQLSchema)]
    pub struct TicketSchema {
        pub tickets: RegressTickets,
        pub tickets_id: MysqlRegressTicketsId,
    }

    fn apply(connection: &mut mysql::Conn, statements: &[String]) {
        for statement in statements {
            connection
                .query_drop(statement)
                .unwrap_or_else(|error| panic!("MySQL rejected `{statement}`: {error}"));
        }
    }

    fn catalog_defaults(connection: &mut mysql::Conn) -> [String; 4] {
        CATALOG_DEFAULTS.map(|query| {
            connection
                .query_first::<String, _>(query)
                .expect("read catalog defaults")
                .expect("catalog value")
        })
    }

    fn pending<S>(desired: &S) -> Vec<String>
    where
        S: MigrationSchema,
    {
        let mut connection = connect();
        let defaults = catalog_defaults(&mut connection);
        let (mut db, ()) = Drizzle::<mysql::Conn, ()>::new(connection);
        let live = db.introspect().expect("introspect");
        push_plan(live, desired, defaults)
    }

    fn generate_apply_and_push<S: MigrationSchema + Default>() {
        let schema = S::default();
        let mut connection = connect();
        let create =
            drizzle::migrations::diff(&Snapshot::empty(Dialect::MySQL), &schema.to_snapshot())
                .expect("generate the initial migration");
        apply(&mut connection, &create.statements);
        let after_generate = pending(&schema);
        assert!(
            after_generate.is_empty(),
            "push after the generated migration: {after_generate:#?}"
        );

        drop_all(&mut connection);
        let (mut db, ()) = Drizzle::<mysql::Conn, ()>::new(connect());
        db.push(&schema).expect("push");
        let after_push = pending(&schema);
        assert!(after_push.is_empty(), "second push: {after_push:#?}");
        db.push(&schema).expect("repeated push");
    }

    #[test]
    fn generated_migrations_apply_and_push_has_nothing_left_to_do() {
        let _guard = empty_database();
        generate_apply_and_push::<RegressionSchema>();
        drop_all(&mut connect());
        generate_apply_and_push::<TicketSchema>();
    }

    /// `create()` declares the index with its table too, without the options
    /// that only `CREATE INDEX` has.
    #[test]
    fn a_schema_creates_an_auto_increment_column_with_its_index() {
        #[MySQLTable(NAME = "mysql_regress_orders")]
        pub struct RegressOrders {
            #[column(PRIMARY)]
            pub tenant: u64,
            #[column(PRIMARY, AUTO_INCREMENT)]
            pub id: u64,
        }

        #[MySQLIndex(unique, using = "btree", algorithm = "inplace", lock = "none")]
        pub struct RegressOrdersId(RegressOrders::id);

        #[MySQLIndex]
        pub struct RegressOrdersTenant(RegressOrders::tenant);

        #[derive(MySQLSchema)]
        pub struct WithIndex {
            pub orders: RegressOrders,
            pub by_id: RegressOrdersId,
            pub by_tenant: RegressOrdersTenant,
        }

        #[derive(MySQLSchema)]
        pub struct WithoutIndex {
            pub orders: RegressOrders,
            pub by_tenant: RegressOrdersTenant,
        }

        let _guard = empty_database();
        let mut connection = connect();
        let statements = WithIndex::new().create_statements().unwrap();
        assert_eq!(statements.len(), 2, "{statements:?}");
        apply(&mut connection, &statements);

        let error = WithoutIndex::new().create_statements().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("must come first in a key or an index"),
            "{error}"
        );
    }

    fn snapshot(source: &str) -> Snapshot {
        let parsed = SchemaParser::parse(source);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        Snapshot::from_parse_result(&parsed, Dialect::MySQL)
    }

    /// Applies each schema version's generated migration in turn and
    /// returns the last snapshot.
    fn migrate(
        connection: &mut mysql::Conn,
        mut previous: Snapshot,
        versions: &[(&str, DiffOptions)],
    ) -> Snapshot {
        for (source, options) in versions {
            let next = snapshot(source);
            let plan = diff_with(&previous, &next, options).expect("plan migration");
            apply(connection, &plan.statements);
            previous = next;
        }
        previous
    }

    fn index_count(connection: &mut mysql::Conn, table: &str) -> usize {
        connection
            .exec_first::<usize, _, _>(
                "SELECT COUNT(DISTINCT INDEX_NAME) FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                (table,),
            )
            .expect("count indexes")
            .unwrap_or_default()
    }

    /// The index of an `AUTO_INCREMENT` column can be the one of a foreign
    /// key, which comes and goes with other keys.
    #[test]
    fn a_foreign_key_that_indexes_an_auto_increment_column_can_change() {
        let _guard = empty_database();
        let mut connection = connect();

        let users = "#[MySQLTable(NAME = \"mysql_regress_seat_users\")]
             pub struct Users { #[column(PRIMARY)] pub id: u64 }";
        let seats = |keys: &str, id: &str, rest: &str| {
            format!(
                "{users} #[MySQLTable(NAME = \"mysql_regress_seats\")]
                 pub struct Seats {{ #[column({keys})] pub tenant: u64, {id} }} {rest}"
            )
        };
        let by_id = "#[MySQLIndex] pub struct ById(Seats::id);";
        let both = "PRIMARY, AUTO_INCREMENT, REFERENCES = Users::id";
        let with_key = seats("PRIMARY", &format!("#[column({both})] pub id: u64"), "");
        let with_both = seats("PRIMARY", &format!("#[column({both})] pub id: u64"), by_id);
        let id_first = seats(
            "NAME = \"tenant\"",
            &format!("#[column({both})] pub id: u64"),
            "",
        );
        let auto = "#[column(PRIMARY, AUTO_INCREMENT)] pub id: u64";
        let with_index = seats("PRIMARY", auto, by_id);
        let without = seats("PRIMARY", "#[column(PRIMARY)] pub id: u64", "");
        let moved = seats(
            "PRIMARY, name = \"tenant\"",
            "#[column(PRIMARY)] pub id: u64, #[column(REFERENCES = Users::id)] pub user: u64",
            "",
        );
        let gone = seats("PRIMARY", "", "");

        for versions in [
            &[&with_key, &with_both, &with_key, &with_index, &with_key][..],
            &[&with_key, &id_first, &with_key, &with_both],
            &[&with_key, &without, &with_key, &gone, &with_key],
            &[&with_index, &with_key, &moved, &with_both, &gone],
        ] {
            drop_all(&mut connection);
            let versions: Vec<_> = versions
                .iter()
                .map(|source| (source.as_str(), DiffOptions::new()))
                .collect();
            migrate(&mut connection, Snapshot::empty(Dialect::MySQL), &versions);
        }
    }

    #[test]
    fn generated_alterations_run_on_mysql() {
        let _guard = empty_database();
        let mut connection = connect();

        let none = DiffOptions::new;
        let current = migrate(
            &mut connection,
            Snapshot::empty(Dialect::MySQL),
            &[
                // AUTO_INCREMENT primary key with a generated column.
                (
                    r#"
#[MySQLTable(NAME = "mysql_regress_alter_parent")]
pub struct Parent { #[column(PRIMARY)] pub id: u64 }
#[MySQLTable(NAME = "mysql_regress_alter", CHECK(name = "mysql_regress_alter_chk", expr = "qty > 0"))]
pub struct Alter {
    #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64,
    pub tenant: u64,
    pub qty: i32,
    #[column(generated(STORED, "qty + 1"))] pub qty_next: i32,
    #[column(VARCHAR(40))] pub email: String,
    #[column(REFERENCES = Parent::id)] pub parent_id: u64,
}
"#,
                    none(),
                ),
                // Rename qty -> amount while a new column takes the old name;
                // widen the key of the AUTO_INCREMENT column; make email
                // unique; drop the foreign key.
                (
                    r#"
#[MySQLTable(NAME = "mysql_regress_alter_parent")]
pub struct Parent { #[column(PRIMARY)] pub id: u64 }
#[MySQLTable(NAME = "mysql_regress_alter", CHECK(name = "mysql_regress_alter_chk", expr = "amount > 0 AND qty < 100"))]
pub struct Alter {
    #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64,
    #[column(PRIMARY)] pub tenant: u64,
    pub amount: i32,
    #[column(DEFAULT = 0)] pub qty: i32,
    #[column(generated(STORED, "qty + 1"))] pub qty_next: i32,
    #[column(VARCHAR(40), UNIQUE)] pub email: String,
    pub parent_id: u64,
}
"#,
                    DiffOptions::new().rename_column("mysql_regress_alter", "qty", "amount"),
                ),
                // Changing the unique column must not add another index.
                (
                    r#"
#[MySQLTable(NAME = "mysql_regress_alter_parent")]
pub struct Parent { #[column(PRIMARY)] pub id: u64 }
#[MySQLTable(NAME = "mysql_regress_alter", CHECK(name = "mysql_regress_alter_chk", expr = "amount > 0 AND qty < 100"))]
pub struct Alter {
    #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64,
    #[column(PRIMARY)] pub tenant: u64,
    pub amount: i32,
    #[column(DEFAULT = 0)] pub qty: i32,
    #[column(generated(STORED, "qty + 1"))] pub qty_next: i32,
    #[column(VARCHAR(60), UNIQUE)] pub email: String,
    pub parent_id: u64,
}
"#,
                    none(),
                ),
            ],
        );
        let (_, create): (String, String) = connection
            .query_first("SHOW CREATE TABLE `mysql_regress_alter`")
            .expect("inspect table")
            .expect("table exists");
        assert!(create.contains("PRIMARY KEY (`id`,`tenant`)"), "{create}");
        assert!(create.contains("(`qty` + 1)"), "{create}");
        assert!(!create.contains("`amount` + 1"), "{create}");
        assert!(create.contains("(`amount` > 0)"), "{create}");
        assert!(create.contains("(`qty` < 100)"), "{create}");
        // PRIMARY plus one unique index on email; the dropped foreign key
        // took the index InnoDB created for it along.
        assert_eq!(
            index_count(&mut connection, "mysql_regress_alter"),
            2,
            "{create}"
        );

        // Dropping UNIQUE drops its index.
        migrate(
            &mut connection,
            current,
            &[(
                r#"
#[MySQLTable(NAME = "mysql_regress_alter_parent")]
pub struct Parent { #[column(PRIMARY)] pub id: u64 }
#[MySQLTable(NAME = "mysql_regress_alter", CHECK(name = "mysql_regress_alter_chk", expr = "amount > 0 AND qty < 100"))]
pub struct Alter {
    #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64,
    #[column(PRIMARY)] pub tenant: u64,
    pub amount: i32,
    #[column(DEFAULT = 0)] pub qty: i32,
    #[column(generated(STORED, "qty + 1"))] pub qty_next: i32,
    #[column(VARCHAR(60))] pub email: String,
    pub parent_id: u64,
}
"#,
                none(),
            )],
        );
        assert_eq!(index_count(&mut connection, "mysql_regress_alter"), 1);
    }

    #[test]
    fn foreign_key_to_a_table_outside_the_schema_runs_on_mysql() {
        // drizzle-orm#6534: the referenced table exists in the database but
        // not in the schema.
        let _guard = empty_database();
        let mut connection = connect();
        connection
            .query_drop("CREATE TABLE mysql_regress_accounts (id bigint unsigned PRIMARY KEY)")
            .expect("create the referenced table");
        migrate(
            &mut connection,
            Snapshot::empty(Dialect::MySQL),
            &[
                (
                    r#"#[MySQLTable(NAME = "mysql_regress_wallets")]
pub struct Wallets { #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64 }"#,
                    DiffOptions::new(),
                ),
                (
                    r#"#[MySQLTable(NAME = "mysql_regress_wallets")]
pub struct Wallets {
    #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64,
    #[column(REFERENCES = MysqlRegressAccounts::id)] pub owner: Option<u64>,
}"#,
                    DiffOptions::new(),
                ),
            ],
        );
        let referenced: Option<String> = connection
            .query_first(
                "SELECT REFERENCED_TABLE_NAME FROM information_schema.KEY_COLUMN_USAGE \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'mysql_regress_wallets' \
                 AND REFERENCED_TABLE_NAME IS NOT NULL",
            )
            .expect("read the foreign key");
        assert_eq!(referenced.as_deref(), Some("mysql_regress_accounts"));
    }

    #[test]
    fn key_and_generated_column_transitions_run_on_mysql() {
        let _guard = empty_database();
        let mut connection = connect();
        let versions = [
            // Composite key containing the AUTO_INCREMENT column.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys { #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64, #[column(PRIMARY)] pub tenant: u64 }"#,
            // Back to a single-column AUTO_INCREMENT key.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys { #[column(PRIMARY, AUTO_INCREMENT)] pub id: u64, pub tenant: u64 }"#,
            // The key moves off the column, which stops auto-incrementing.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys { pub id: u64, #[column(PRIMARY)] pub tenant: u64 }"#,
            // A new AUTO_INCREMENT primary key column.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys { #[column(PRIMARY, AUTO_INCREMENT)] pub serial: u64, pub id: u64, pub tenant: u64 }"#,
            // Generated columns are added after the columns they read.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys {
    #[column(PRIMARY, AUTO_INCREMENT)] pub serial: u64, pub id: u64, pub tenant: u64,
    #[column(generated(STORED, "zz_base * 2"))] pub a_double: i32,
    pub zz_base: i32,
    #[column(generated(VIRTUAL, "zz_base * 3"))] pub b_triple: i32,
}"#,
            // ... and dropped before them.
            r#"#[MySQLTable(NAME = "mysql_regress_keys")]
pub struct Keys { #[column(PRIMARY, AUTO_INCREMENT)] pub serial: u64, pub id: u64, pub tenant: u64 }"#,
        ];
        let mut previous = Snapshot::empty(Dialect::MySQL);
        for source in versions {
            let next = snapshot(source);
            let plan = drizzle::migrations::diff(&previous, &next).expect("plan");
            apply(&mut connection, &plan.statements);
            previous = next;
        }
    }

    #[test]
    fn table_character_set_changes_reach_inheriting_columns() {
        let _guard = empty_database();
        let mut connection = connect();
        migrate(
            &mut connection,
            Snapshot::empty(Dialect::MySQL),
            &[
                (
                    r#"#[MySQLTable(NAME = "mysql_regress_charset", DEFAULT_CHARSET = "latin1")]
pub struct Charset { #[column(PRIMARY)] pub id: u64, #[column(VARCHAR(20))] pub name: String, #[column(VARCHAR(20), CHARSET = "ascii")] pub code: String }"#,
                    DiffOptions::new(),
                ),
                (
                    r#"#[MySQLTable(NAME = "mysql_regress_charset", DEFAULT_CHARSET = "utf8mb4")]
pub struct Charset { #[column(PRIMARY)] pub id: u64, #[column(VARCHAR(20))] pub name: String, #[column(VARCHAR(20), CHARSET = "ascii")] pub code: String }"#,
                    DiffOptions::new(),
                ),
            ],
        );
        let charsets: Vec<(String, String)> = connection
            .query(
                "SELECT COLUMN_NAME, CHARACTER_SET_NAME FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'mysql_regress_charset' \
                 AND CHARACTER_SET_NAME IS NOT NULL ORDER BY COLUMN_NAME",
            )
            .expect("read column charsets");
        assert_eq!(
            charsets,
            [
                ("code".to_string(), "ascii".to_string()),
                ("name".to_string(), "utf8mb4".to_string()),
            ]
        );

        // Push can return the table to the database default.
        let desired = snapshot(
            r#"#[MySQLTable(NAME = "mysql_regress_charset")]
pub struct Charset { #[column(PRIMARY)] pub id: u64, #[column(VARCHAR(20))] pub name: String, #[column(VARCHAR(20), CHARSET = "ascii")] pub code: String }"#,
        );
        let defaults = catalog_defaults(&mut connection);
        let (mut db, ()) = Drizzle::<mysql::Conn, ()>::new(connect());
        let live = db.introspect().expect("introspect");
        let plan = plan_against(live, &desired, defaults.clone());
        assert!(
            plan.iter().all(|statement| !statement.contains("=DEFAULT")),
            "{plan:#?}"
        );
        apply(&mut connection, &plan);
        let live = db.introspect().expect("introspect");
        let remaining = plan_against(live, &desired, defaults);
        assert!(remaining.is_empty(), "{remaining:#?}");
    }

    fn plan_against(live: Snapshot, desired: &Snapshot, defaults: [String; 4]) -> Vec<String> {
        let [database, engine, charset, collation] = defaults;
        let (Snapshot::MySQL(live), Snapshot::MySQL(wanted)) = (&live, desired) else {
            panic!("MySQL snapshots expected");
        };
        let live = live
            .prepare_for_push(wanted, &database, &RenameHints::new())
            .expect("prepare the live snapshot for push");
        diff_with(
            &Snapshot::MySQL(live),
            desired,
            &DiffOptions::new().mysql_catalog_defaults(
                MySQLCatalogDefaults::new()
                    .engine(engine)
                    .charset(charset)
                    .collation(collation),
            ),
        )
        .expect("plan push")
        .statements
    }
}
