//! The rules for the attributes of a schema, which the macros and the parser
//! of schema files share. What a rule rejects, the database rejects when it
//! creates the table or inserts the default, or the program could not read
//! back.

use drizzle_migrations::parser::SchemaParser;

fn errors(code: &str) -> String {
    SchemaParser::parse(code).errors.join("\n")
}

/// The errors of a schema with one table that has `fields`.
fn table_errors(macro_call: &str, fields: &str) -> String {
    errors(&format!("#[{macro_call}]\nstruct T {{ {fields} }}"))
}

#[track_caller]
fn assert_rejects(macro_call: &str, cases: &[(&str, &str)]) {
    for (fields, expected) in cases {
        let errors = table_errors(macro_call, fields);
        assert!(
            errors.contains(expected),
            "{macro_call} {{ {fields} }}: expected `{expected}` in `{errors}`"
        );
    }
}

#[track_caller]
fn assert_accepts(macro_call: &str, cases: &[&str]) {
    for fields in cases {
        assert_eq!(
            table_errors(macro_call, fields),
            "",
            "{macro_call} {{ {fields} }}"
        );
    }
}

#[test]
fn every_dialect() {
    for macro_call in ["SQLiteTable", "PostgresTable", "MySQLTable"] {
        assert_rejects(
            macro_call,
            &[
                ("", "needs at least one column"),
                ("#[column(primary)] id: Option<i64>", "primary"),
                ("id: i64, #[column(name = \"id\")] other: i64", "id"),
                ("a_b: i64, aB: i64", "both have the type `AB`"),
                ("new: i64", "`#[column(name = \"new\")]`"),
                ("TABLE_NAME: i64", "`#[column(name = \"TABLE_NAME\")]`"),
                (
                    "#[column(default = \"x\")] n: i32",
                    "cannot hold the default `\"x\"`",
                ),
                (
                    "#[column(enum, default = 1.5)] role: Role",
                    "`role` is an enum",
                ),
            ],
        );
        assert_accepts(
            macro_call,
            &[
                "a1: i64, a_1: i64, source: i64, columns: i64",
                "#[column(name = \"new\")] renamed: i64",
                "#[column(default = -5)] n: i32",
                "#[column(default = \"it's\")] s: String",
            ],
        );
    }
}

#[test]
fn sqlite() {
    assert_rejects(
        "SQLiteTable(without_rowid)",
        &[("id: i64", "needs a primary key")],
    );
    assert_accepts(
        "SQLiteTable(without_rowid)",
        &["#[column(primary)] id: i64"],
    );
    assert_rejects(
        "SQLiteTable",
        &[(
            "a: i64, #[column(primary, generated(stored, \"a\"))] b: i64",
            "is generated",
        )],
    );
    assert_rejects(
        "SQLiteTable",
        &[
            ("#[column(default = 300)] n: u8", "300"),
            ("#[column(default = 1.5)] n: i32", "1.5"),
            ("#[column(default = 2)] b: bool", "INTEGER"),
            ("#[column(default = 5)] s: String", "TEXT"),
            ("#[column(default = \"x\")] b: Vec<u8>", "BLOB"),
            (
                "#[column(generated(stored, \"1\"))] a: i64",
                "a column that is not generated",
            ),
        ],
    );
    assert_rejects(
        "SQLiteTable(strict)",
        &[("#[column(numeric)] price: Price", "a STRICT table")],
    );
    assert_accepts(
        "SQLiteTable",
        &[
            "#[column(default = 1)] f: f64",
            "#[column(default = true)] b: bool",
            "#[column(default = \"2024-01-01\")] day: NaiveDate",
        ],
    );
}

#[test]
fn postgres() {
    assert_rejects(
        "PostgresTable",
        &[
            ("#[column(serial)] id: Option<i32>", "Option"),
            ("#[column(identity)] id: Option<i64>", "Option"),
            ("#[column(identity)] id: String", "`i16`, `i32` or `i64`"),
            (
                "#[column(identity(always, increment = 0))] id: i64",
                "`increment`",
            ),
            ("#[column(identity(always, cache = 0))] id: i64", "`cache`"),
            (
                "#[column(identity(always, start = 0))] id: i64",
                "`start` (0)",
            ),
            (
                "#[column(identity(always, min_value = 9, max_value = 3))] id: i64",
                "must be less",
            ),
            (
                "#[column(identity(always, max_value = 40000))] id: i16",
                "cannot hold the options",
            ),
            ("#[column(collate = \"C\")] n: i32", "character type"),
            ("#[column(default = 1)] b: bool", "BOOLEAN"),
            ("#[column(default = true)] n: i32", "`true`"),
            ("#[column(default = \"1.5\")] n: i32", "\"1.5\""),
            ("#[column(default = \"1__0\")] n: i32", "1__0"),
            ("#[column(default = \"1_000\")] f: f64", "1_000"),
            ("#[column(default = \"1e500\")] f: f64", "1e500"),
            ("#[column(default = 1e39)] f: f32", "1e39"),
            ("#[column(default = 1e400)] f: f64", "1e400"),
            ("#[column(default = 3.4028236e38)] f: f32", "3.4028236e38"),
            ("#[column(default = 1e-50)] f: f32", "1e-50"),
            ("#[column(default = \"1e-400\")] f: f64", "1e-400"),
            ("#[column(default = \"0b1\")] f: f32", "0b1"),
            ("#[column(default = \"0o17\")] f: f64", "0o17"),
            ("#[column(default = 32767.5)] n: i16", "32767.5"),
            (
                "#[column(default = 9223372036854775807.5)] n: i64",
                "9223372036854775807.5",
            ),
            (
                "#[column(primary, generated(virtual, \"n\"))] id: i32, n: i32",
                "must be `stored`",
            ),
            ("#[column(default = 40000)] n: i16", "40000"),
            (
                "#[column(varchar(3), default = \"four\")] s: String",
                "\"four\"",
            ),
            ("#[column(numeric)] n: Decimal", "`numeric(p, s)`"),
            ("#[column(numeric(0))] n: Decimal", "greater than zero"),
            ("#[column(numeric(4, 2, 1))] n: Decimal", "`numeric(p, s)`"),
            ("#[column(numeric(4, 2))] n: f64", "rust_decimal::Decimal"),
            (
                "#[column(numeric(4, 2), default = 100)] n: Decimal",
                "`100`",
            ),
            (
                "#[column(numeric(4, 2), default = \"Infinity\")] n: Decimal",
                "Infinity",
            ),
        ],
    );
    assert_accepts(
        "PostgresTable",
        &[
            "#[column(identity(always, start = -1, increment = -1))] id: i64",
            "#[column(identity(always, start = 5, min_value = 0))] id: i32",
            "#[column(collate = \"C\")] s: String",
            "#[column(default = \"yes\")] b: bool",
            "#[column(default = \"NaN\")] f: f64",
            "#[column(default = \"-infinity\")] f: f32",
            "#[column(default = \"0x1F\")] f: f64",
            "#[column(default = 3.4028235e38)] f: f32",
            "#[column(default = \"0.0\")] f: f32",
            "#[column(default = 32767.4)] n: i16",
            "#[column(default = 9223372036854775807.4)] n: i64",
            "#[column(default = \"0o17\")] n: Decimal",
            "#[column(numeric(4, 2), default = 99.99)] n: Decimal",
            "#[column(numeric(2, -3), default = \"99000\")] n: Decimal",
            "#[column(numeric(4))] n: Vec<Decimal>",
            "#[column(default = \"1e500\")] n: Decimal",
            "#[column(default = \"0x_1F\")] n: i32",
            "#[column(default = \"1_000\")] n: i32",
            "#[column(default = \"1_000.5\")] n: Decimal",
            "#[column(default = \"0x1F\")] n: Decimal",
            "#[column(varchar(3), default = \"abc\")] s: String",
            "#[column(default = 1)] f: f64",
            "#[column(default = \"{}\")] tags: Vec<String>",
        ],
    );
    assert_rejects(
        "PostgresTable(temporary, schema = \"app\")",
        &[("id: i32", "remove `schema`")],
    );
}

#[test]
fn postgres_temporary_and_permanent_tables_cannot_share_a_name() {
    let errors = errors(
        "#[PostgresTable(name = \"t\")] struct Kept { #[column(primary)] id: i32 }
         #[PostgresTable(name = \"t\", temporary)] struct Mine { #[column(primary)] id: i32 }",
    );
    assert!(errors.contains("both named `t`"), "{errors}");
}

#[test]
fn postgres_references_between_kinds_of_tables() {
    let schema = |target: &str, table: &str| {
        errors(&format!(
            "#[PostgresTable{target}]
             struct Target {{ #[column(primary)] id: i32 }}
             #[PostgresTable{table}]
             struct Source {{ #[column(references = Target::id)] target: i32 }}"
        ))
    };
    for (target, table) in [("(unlogged)", ""), ("(temporary)", ""), ("", "(temporary)")] {
        let errors = schema(target, table);
        assert!(
            errors.contains("references `Target`"),
            "{target} {table}: {errors}"
        );
    }
    for (target, table) in [("(unlogged)", "(unlogged)"), ("", "(unlogged)"), ("", "")] {
        assert_eq!(schema(target, table), "", "{target} {table}");
    }
}

#[test]
fn postgres_policies() {
    let policy = |keys: &str| {
        errors(&format!(
            "#[PostgresTable(rls)]
             struct T {{ #[column(primary)] id: i32 }}
             #[PostgresPolicy({keys})]
             struct P(T);"
        ))
    };
    assert!(policy("for = \"SELECT\", with_check = \"true\"").contains("`with_check`"));
    assert!(policy("with_check = \"true\", for = \"DELETE\"").contains("`with_check`"));
    assert!(policy("for = \"INSERT\", using = \"true\"").contains("`using`"));
    assert_eq!(
        policy("for = \"UPDATE\", using = \"true\", with_check = \"true\""),
        ""
    );
}

#[test]
fn mysql() {
    let key = "#[column(primary)] id: u64, ";
    assert_rejects(
        "MySQLTable",
        &[
            ("#[column(auto_increment)] id: u64", "`primary` or `unique`"),
            (
                "#[column(primary, auto_increment)] id: String",
                "auto_increment",
            ),
            (
                "#[column(unique, auto_increment)] id: Option<u64>",
                "Option",
            ),
            ("#[column(charset = \"utf8mb4\")] v: i32", "charset"),
            (
                "#[column(charset = \"latin1\", collate = \"utf8mb4_bin\")] v: String",
                "is not a collation of the character set `latin1`",
            ),
            (
                "#[column(on_update = \"CURRENT_TIMESTAMP\")] v: i32",
                "on_update",
            ),
            ("#[column(set(\"a\", \"A\"))] v: String", "already a value"),
            ("#[column(set(\"a,b\"))] v: String", "comma"),
            (
                "#[column(set(\"a\", \"b\"), default = \"a,c\")] v: String",
                "`v` is SET('a', 'b'), which cannot hold the default `\"a,c\"`",
            ),
            ("#[column(set(\"a\", \"b\"), default = 1)] v: String", "`1`"),
            (
                "#[column(set(\"a\", \"b\"), default = \" \")] v: String",
                "`\" \"`",
            ),
            ("#[column(set(\"-1\"), default = -1)] v: String", "`-1`"),
            (
                "#[column(varchar(9), default = 1e400)] v: String",
                "`1e400`",
            ),
            ("#[column(varchar(2), default = 1e4)] v: String", "`1e4`"),
            ("#[column(default = -1)] v: u32", "`-1`"),
            ("#[column(default = 300)] v: u8", "`300`"),
            ("#[column(default = \"0x1F\")] v: i32", "0x1F"),
            ("#[column(default = 2147483647.5)] v: i32", "2147483647.5"),
            ("#[column(default = \"true\")] v: bool", "\"true\""),
            ("#[column(default = \"NaN\")] v: f64", "NaN"),
            ("#[column(default = \"1e500\")] v: f64", "1e500"),
            ("#[column(default = 1e39)] v: f32", "1e39"),
            ("#[column(decimal(5, 2), default = 1000)] v: String", "1000"),
            ("#[column(decimal(5, 2), default = \"\")] v: String", "\"\""),
            (
                "#[column(varchar(3), default = \"four\")] v: String",
                "\"four\"",
            ),
            ("#[column(varchar(3), default = 12345)] v: String", "12345"),
            (
                "#[column(decimal(5, 2), default = 999.995)] v: String",
                "999.995",
            ),
            (
                "#[column(decimal(5), default = 99999.5)] v: String",
                "99999.5",
            ),
            ("#[column(default = -0.4)] v: u8", "-0.4"),
            (
                "#[column(default = 9223372036854775807.5)] v: i64",
                "9223372036854775807.5",
            ),
            (
                "#[column(binary(3), default = b\"abcd\")] v: Vec<u8>",
                "BINARY(3), which cannot hold the default `b\"abcd\"`",
            ),
            ("#[column(default = b\"ab\")] v: i8", "b\"ab\""),
            (
                "#[column(enum, default = 1)] role: Role",
                "`role` is an enum",
            ),
        ],
    );
    assert_rejects(
        "MySQLTable(charset = \"latin1\", collate = \"utf8mb4_bin\")",
        &[(key, "is not a collation")],
    );
    assert_accepts(
        "MySQLTable",
        &[
            "#[column(charset = \"utf8\", collate = \"utf8mb3_bin\")] v: String",
            "#[column(charset = \"binary\", collate = \"binary\")] v: String",
            "#[column(set(\"a\", \"b\"), default = \"b,A\")] v: String",
            "#[column(set(\"a\", \"b\"), default = \"\")] v: String",
            "#[column(set(\"a\", \"b\"), default = \"b \")] v: String",
            "#[column(set(\"1\", \"2\"), default = 2)] v: String",
            "#[column(set(\"1\", \"2\"), default = true)] v: String",
            "#[column(set(\"1.5\"), default = 1.5)] v: String",
            "#[column(varchar(3), default = 1.0e2)] v: String",
            "#[column(varchar(3), default = 1e4)] v: String",
            "#[column(varchar(5), default = 1e-5)] v: String",
            "#[column(default = 1.5)] v: i32",
            "#[column(default = \"1.5\")] v: i32",
            "#[column(default = \"5e2\")] v: i32",
            "#[column(default = \"9223372036854775807\")] v: i64",
            "#[column(default = true)] v: bool",
            "#[column(decimal(5, 2), default = 999.99)] v: String",
            "#[column(decimal(20), default = 99999999999999999999)] v: String",
            "#[column(varchar(3), default = 123)] v: String",
            "#[column(decimal(5, 2), default = 999.994)] v: String",
            "#[column(default = \"-0.4\")] v: u8",
            "#[column(default = 9223372036854775807.4)] v: i64",
            "#[column(binary(3), default = b\"abc\")] v: Vec<u8>",
            "#[column(default = b\"a\")] v: i8",
            "#[column(datetime(3), default = (NOW()))] v: String",
            "#[column(primary)] tenant: u64, #[column(primary, auto_increment)] id: u64",
        ],
    );
    assert_accepts(
        "MySQLTable(unique(id))",
        &["#[column(auto_increment)] id: u64"],
    );
}

#[test]
fn mysql_timestamps_have_the_precision_of_the_column() {
    let field = |ty: &str, keys: &str| {
        table_errors("MySQLTable", &format!("#[column({ty}, {keys})] at: String"))
    };
    for keys in ["default = NOW()", "on_update = \"CURRENT_TIMESTAMP\""] {
        assert!(
            field("datetime(3)", keys).contains("`CURRENT_TIMESTAMP(3)`"),
            "{keys}"
        );
        assert_eq!(field("datetime", keys), "", "{keys}");
    }
    assert!(field("timestamp", "on_update = \"NOW(6)\"").contains("`CURRENT_TIMESTAMP`"));
    assert_eq!(field("timestamp(6)", "on_update = \"NOW(6)\""), "");
}

#[test]
fn columns_of_an_index() {
    for (index, column, expected) in [
        ("SQLiteIndex", "#[index(prefix = 3)]", "expected one of"),
        ("SQLiteIndex", "#[index(asc, desc)]", "set twice"),
        ("SQLiteIndex", "#[index(expr = 3)]", "string"),
        (
            "PostgresIndex",
            "#[index(collate = \"C\", collate = \"POSIX\")]",
            "set twice",
        ),
        (
            "PostgresIndex",
            "#[index(nulls_first, nulls_last)]",
            "set twice",
        ),
        (
            "SQLiteIndex",
            "#[column(unique)]",
            "belongs on the table's field",
        ),
        (
            "MySQLIndex",
            "#[column(unique)]",
            "belongs on the table's field",
        ),
    ] {
        let table = index.replace("Index", "Table");
        let errors = errors(&format!(
            "#[{table}]\nstruct T {{ id: i64 }}\n#[{index}]\nstruct I({column} T::id);"
        ));
        assert!(errors.contains(expected), "{index}: {errors}");
    }
}

#[test]
fn a_unique_column_of_a_composite_key_stays_unique() {
    use drizzle_migrations::Snapshot;
    use drizzle_types::Dialect;

    for (name, dialect) in [
        ("SQLiteTable", Dialect::SQLite),
        ("PostgresTable", Dialect::PostgreSQL),
        ("MySQLTable", Dialect::MySQL),
    ] {
        let snapshot = |fields: &str| {
            let code = format!("#[{name}]\nstruct T {{ {fields} }}");
            let result = SchemaParser::parse(&code);
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            format!("{:?}", Snapshot::from_parse_result(&result, dialect))
        };
        let is_unique = |snapshot: &str| {
            snapshot.contains("unique: true") || snapshot.contains("UniqueConstraint")
        };
        let composite = snapshot("#[column(primary, unique)] a: i64, #[column(primary)] b: i64");
        assert!(is_unique(&composite), "{composite}");
        let single = snapshot("#[column(primary, unique)] a: i64");
        assert!(!is_unique(&single), "{single}");
    }
}

#[test]
fn defaults_with_operators_are_sql() {
    let table = |macro_call: &str, default: &str| {
        let code =
            format!("#[{macro_call}]\nstruct T {{ #[column(default = {default})] v: bool }}");
        let result = SchemaParser::parse(&code);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let table = result.tables.into_values().next().unwrap();
        table.fields[0].spec.default.clone().unwrap()
    };
    for (default, sql) in [
        ("!true", "(NOT TRUE)"),
        ("true && 1 < 2", "(TRUE AND (1 < 2))"),
        ("1 + 2 * 3 < 4", "(1 + 2 * 3) < 4"),
    ] {
        assert_eq!(table("PostgresTable", default), sql);
    }
    assert_eq!(table("SQLiteTable", "!true"), "(NOT 1)");
}

/// A build has one of the items behind `#[cfg(...)]` predicates that exclude
/// each other, and none behind `#[cfg(test)]`.
mod cfg {
    use drizzle_migrations::Snapshot;
    use drizzle_migrations::parser::{ParseResult, SchemaParser};
    use drizzle_types::Dialect;
    use drizzle_types::postgres::ddl::PostgresEntity;
    use drizzle_types::sqlite::ddl::SQLiteEntity;

    const USERS: &str = "#[SQLiteTable] pub struct Users { #[column(primary)] pub id: i64 }";
    const TEST: &str = "#[SQLiteTable] struct Users { other: i64 }
                        #[derive(SQLiteSchema)] struct Schema { users: Users }";

    fn parse(files: &[(&str, &str)]) -> ParseResult {
        SchemaParser::parse_files(files.iter().copied())
    }

    /// The columns and indexes of the snapshot, and the parser's warnings.
    fn names(files: &[(&str, &str)]) -> (Vec<String>, String) {
        let result = parse(files);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let Snapshot::SQLite(snapshot) = Snapshot::from_parse_result(&result, Dialect::SQLite)
        else {
            unreachable!()
        };
        let names = snapshot.ddl.iter().filter_map(|entity| match entity {
            SQLiteEntity::Column(column) => Some(column.name.to_string()),
            SQLiteEntity::Index(index) => Some(index.name.to_string()),
            _ => None,
        });
        (names.collect(), result.warnings.join("\n"))
    }

    #[test]
    fn tests_have_no_tables_of_the_database() {
        let in_module = format!("#[cfg(test)] mod tests {{ {TEST} }} {USERS}");
        let of_file = format!("#[cfg(test)] mod tests; {USERS}");
        let in_inline = format!("#[cfg(test)] mod tests {{ mod fixtures; }} {USERS}");
        let of_fixtures = format!("#[cfg(test)] mod fx; {USERS}");
        let of_path = format!("#[cfg(test)] #[path = \"db_test.rs\"] mod tests; {USERS}");
        let of_inline_path =
            format!("mod a {{ #[cfg(test)] #[path = \"db_test.rs\"] mod tests; }} {USERS}");
        for files in [
            &[("schema.rs", &*in_module)][..],
            &[("src/lib.rs", &*of_file), ("src/tests.rs", TEST)],
            &[("src/lib.rs", &*of_file), ("src/tests/a.rs", TEST)],
            &[("src/lib.rs", &*in_inline), ("src/tests/fixtures.rs", TEST)],
            &[("src/lib.rs", &*of_path), ("./src/db_test.rs", TEST)],
            &[("src/db.rs", &*of_path), ("src/db_test.rs", TEST)],
            &[
                ("src/db.rs", &*of_inline_path),
                ("src/db/a/db_test.rs", TEST),
            ],
            &[
                ("src/lib.rs", USERS),
                ("src/a.rs", &format!("#![cfg(test)] {TEST}")),
            ],
            // A program's module is none itself.
            &[
                ("src/bin/schema/fx.rs", TEST),
                ("src/bin/schema.rs", &*of_fixtures),
                ("src/bin/tool.rs", "mod schema;"),
            ],
            // The modules of a file with a `#[path]` are beside it.
            &[
                ("src/testing/fx.rs", TEST),
                ("src/testing/support.rs", "mod fx;"),
                (
                    "src/lib.rs",
                    &format!("#[cfg(test)] #[path = \"testing/support.rs\"] mod support; {USERS}"),
                ),
            ],
            &[
                (
                    "src/schema.rs",
                    &format!("#[cfg(test)] #[path = \"testing\"] mod t {{ mod fx; }} {USERS}"),
                ),
                ("src/testing/fx.rs", TEST),
            ],
            // A module can have the name `main`.
            &[
                ("src/schema.rs", "mod main;"),
                ("src/schema/main.rs", &*of_fixtures),
                ("src/schema/main/fx.rs", TEST),
            ],
            &[
                ("src/lib.rs", USERS),
                ("src/a.rs", "#![cfg(test)] mod fixtures;"),
                ("src/a/fixtures.rs", TEST),
            ],
        ] {
            assert_eq!(
                names(files),
                (vec!["id".to_owned()], String::new()),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_module_with_a_test_double_is_in_the_database() {
        let double = "#[cfg(not(test))] mod db; #[cfg(test)] #[path = \"mock.rs\"] mod db;";
        for files in [
            &[
                ("src/lib.rs", double),
                ("src/db.rs", USERS),
                ("src/mock.rs", TEST),
            ][..],
            &[
                ("src/lib.rs", "pub mod db;"),
                ("src/main.rs", "#[cfg(test)] mod db;"),
                ("src/db.rs", USERS),
            ],
            &[
                ("src/main.rs", "#[cfg(test)] mod db;"),
                ("src/lib.rs", "pub mod db;"),
                ("src/db/mod.rs", USERS),
            ],
            // A test includes the file of the module.
            &[
                ("src/lib.rs", "pub mod db;"),
                ("src/db.rs", USERS),
                (
                    "tests/it.rs",
                    "#![cfg(test)] #[path = \"../src/db.rs\"] mod db;",
                ),
            ],
            &[
                (
                    "src/check.rs",
                    "#[cfg(test)] #[path = \"db.rs\"] mod fixture;",
                ),
                ("src/lib.rs", "pub mod db;"),
                ("src/db.rs", USERS),
            ],
            &[
                (
                    "src/lib.rs",
                    "#[cfg(test)] mod db; #[cfg(not(test))] #[path = \"real.rs\"] mod db;",
                ),
                ("src/db.rs", TEST),
                ("src/real.rs", USERS),
            ],
            // Another crate has a test module of that name.
            &[
                ("crates/c/src/lib.rs", "#[cfg(test)] mod db;"),
                ("crates/util/src/lib.rs", "#![cfg(test)]"),
                ("crates/a/src/db.rs", USERS),
            ],
            &[
                (
                    "src/lib.rs",
                    "#[cfg(test)] #[path = \"test_support/mod.rs\"] mod support; mod db;",
                ),
                ("src/test_support/mod.rs", "mod tables;"),
                ("src/test_support/tables.rs", TEST),
                ("src/db.rs", USERS),
            ],
            // Each file there is a program too.
            &[
                ("src/bin/schema.rs", "#[cfg(test)] mod orders;"),
                ("src/bin/orders.rs", USERS),
            ],
            &[
                ("tests/it.rs", "#![cfg(test)] mod common;"),
                ("tests/common/mod.rs", TEST),
                ("src/db.rs", USERS),
            ],
        ] {
            assert_eq!(
                names(files),
                (vec!["id".to_owned()], String::new()),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_path_says_which_module_a_file_is() {
        let result = parse(&[
            (
                "src/lib.rs",
                "#[path = \"sql/tables.rs\"] mod schema; mod posts;",
            ),
            ("src/sql/tables.rs", USERS),
            (
                "src/posts.rs",
                "#[SQLiteTable] struct Posts { #[column(references = crate::schema::Users::id)] user: i64 }",
            ),
        ]);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let posts = result.table("Posts", Dialect::SQLite).unwrap();
        assert_eq!(posts.foreign_keys().next().unwrap().target, "schema::Users");
    }

    #[test]
    fn features_choose_one_table() {
        let other = "#[SQLiteTable] pub struct Users { other: i64 }
                     #[SQLiteIndex(unique)] pub struct UsersOther(Users::other);";
        let either = format!(
            "#[cfg(feature = \"a\")] mod a {{ {USERS} }}
             #[cfg(not(feature = \"a\"))] mod b {{ {other} }}
             #[SQLiteTable] struct Posts {{ #[column(references = Users::id)] user: i64 }}"
        );
        let (names_of, warnings) = names(&[("schema.rs", &either)]);
        assert_eq!(names_of, ["id", "user"]);
        assert!(
            warnings.contains("keeping `schema::a::Users`"),
            "{warnings}"
        );

        // The one that every build has is kept, wherever it stands.
        let gated = format!("#[cfg(feature = \"a\")] mod a {{ {other} }} mod b {{ {USERS} }}");
        let (names_of, warnings) = names(&[("schema.rs", &gated)]);
        assert_eq!(names_of, ["id"]);
        assert!(
            warnings.contains("keeping `schema::b::Users`"),
            "{warnings}"
        );
    }

    #[test]
    fn what_uses_a_table_that_is_left_out_uses_the_other() {
        let schema = |user: &str| {
            format!(
                "mod a {{ {USERS} }}
                 #[cfg(feature = \"b\")] mod b {{
                     #[SQLiteTable] pub struct Users {{ #[column(primary)] id: i64, other: i64 }}
                 }}
                 {user}"
            )
        };
        let index = schema("#[SQLiteIndex] struct ById(b::Users::id);");
        assert_eq!(names(&[("schema.rs", &index)]).0, ["id", "by_id"]);
        for user in [
            "#[SQLiteIndex] struct ByOther(b::Users::other);",
            "#[SQLiteTable] struct Posts { #[column(references = b::Users::other)] user: i64 }",
        ] {
            let errors = parse(&[("schema.rs", &schema(user))]).errors.join("\n");
            assert!(
                errors.contains("uses `schema::b::Users::other`"),
                "{errors}"
            );
        }
    }

    #[test]
    fn an_index_behind_another_feature_stays() {
        let module = |name: &str, items: &str| {
            format!("#[cfg(feature = \"{name}\")] pub mod {name} {{ {USERS} {items} }}")
        };
        let index = "#[SQLiteIndex] pub struct ById(Users::id);";
        let search = "#[cfg(feature = \"search\")] #[SQLiteIndex] struct ById(b::Users::id);";
        let code = module("a", "") + &module("b", "") + search;
        assert_eq!(names(&[("schema.rs", &code)]).0, ["id", "by_id"]);

        // Of the index that both have, the kept table's stays, wherever it is.
        let code = module("a", "")
            + &module("b", index)
            + "#[cfg(feature = \"a\")] #[SQLiteIndex] struct ById(a::Users::id);";
        let (names_of, warnings) = names(&[("schema.rs", &code)]);
        assert_eq!(names_of, ["id", "by_id"]);
        assert!(warnings.contains("keeping `schema::ById`"), "{warnings}");

        let other = "#[cfg(feature = \"b\")] pub mod b {
             #[SQLiteTable] pub struct Users { #[column(primary)] id: i64, other: i64 }
             #[SQLiteIndex] pub struct ByOther(Users::other); }";
        let (names_of, warnings) = names(&[("schema.rs", &(module("a", "") + other))]);
        assert_eq!(names_of, ["id"]);
        assert!(
            warnings.contains("leave out index `schema::b::ByOther`"),
            "{warnings}"
        );
    }

    #[test]
    fn what_is_left_out_itself_is_not_checked() {
        let module = |name: &str, id: &str| {
            format!(
                "#[cfg(feature = \"{name}\")] mod {name} {{
                     #[SQLiteTable] pub struct Users {{ #[column(primary)] {id}: i64 }}
                     #[SQLiteTable] pub struct Posts {{ #[column(references = Users::{id})] user: i64 }}
                 }}"
            )
        };
        let code = module("a", "id") + &module("b", "uuid");
        assert_eq!(names(&[("schema.rs", &code)]).0, ["id", "user"]);
    }

    #[test]
    fn a_default_is_a_variant_of_the_enum_that_is_kept() {
        let module = |name: &str, variant: &str, table: &str| {
            format!(
                "#[cfg(feature = \"{name}\")] mod {name} {{
                     #[derive(PostgresEnum)] pub enum Role {{ {variant}, User }}
                     #[PostgresTable] pub struct {table} {{ #[column(enum, default = Role::{variant})] role: Role }}
                 }}"
            )
        };
        let code = |variant| module("a", "Admin", "Users") + &module("b", variant, "Members");
        let errors = |code: &str| parse(&[("schema.rs", code)]).errors.join("\n");
        assert_eq!(errors(&code("Admin")), "");
        let errors = errors(&code("Root"));
        assert!(
            errors.contains("`Root` is not a variant of `schema::a::Role`"),
            "{errors}"
        );
    }

    #[test]
    fn a_policy_goes_with_its_table() {
        let module = |name: &str, gate: &str| {
            format!(
                "#[cfg({gate})] mod {name} {{
                     #[PostgresTable] pub struct Users {{ #[column(primary)] id: i32 }}
                     #[PostgresPolicy(using = \"true\")] pub struct Readers(Users);
                 }}"
            )
        };
        let code = module("a", "feature = \"a\"") + &module("b", "not(feature = \"a\")");
        let result = parse(&[("schema.rs", &code)]);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let Snapshot::Postgres(snapshot) =
            Snapshot::from_parse_result(&result, Dialect::PostgreSQL)
        else {
            unreachable!()
        };
        let policies = snapshot.ddl.iter();
        let policies = policies.filter(|entity| matches!(entity, PostgresEntity::Policy(_)));
        assert_eq!(policies.count(), 1);
    }
}

/// The number of an enum that is stored as one is a default, like its label.
#[test]
fn an_enum_default_is_a_label_or_a_number() {
    let default = |table: &str, column: &str, item: &str| {
        let result = SchemaParser::parse(&format!(
            "{item} #[{table}] struct T {{ #[column({column})] level: Level }}"
        ));
        let table = result.tables.values().next().unwrap();
        let default = table.fields[0].spec.default.clone();
        (default.unwrap_or_default(), result.errors.join("\n"))
    };
    let number = "#[derive(SQLiteEnum, PostgresEnum)] enum Level { Low = 1, High = 5 }";
    let text = "#[derive(SQLiteEnum, PostgresEnum)] enum Level { Low, High }";
    for (table, column) in [
        ("SQLiteTable", "enum"),
        ("SQLiteTable", "integer, enum"),
        ("PostgresTable", "enum"),
    ] {
        for value in ["5", "Level::High", "\"High\""] {
            let column = format!("{column}, default = {value}");
            assert_eq!(
                default(table, &column, number),
                ("5".into(), String::new()),
                "{column}"
            );
        }
        let (_, errors) = default(table, &format!("{column}, default = 2"), number);
        assert!(
            errors.contains("`2` is not a variant of `Level`"),
            "{errors}"
        );
    }
    let (_, errors) = default("PostgresTable", "enum, default = 1", text);
    assert!(
        errors.contains("`1` is not a variant of `Level`"),
        "{errors}"
    );
}

#[test]
fn a_reference_to_self_names_the_table() {
    let code = "#[SQLiteTable] struct Nodes { #[column(primary)] id: i64, \
                #[column(references = Self::id)] parent: Option<i64> }";
    let result = SchemaParser::parse(code);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let nodes = result
        .table("Nodes", drizzle_types::Dialect::SQLite)
        .unwrap();
    assert_eq!(nodes.foreign_keys().next().unwrap().target, "Nodes");
}

#[test]
fn keys_of_a_materialized_view() {
    for key in ["using = \"heap\"", "tablespace = \"fast\"", "with_no_data"] {
        let view = |kind: &str| {
            errors(&format!(
                "#[PostgresView({kind}definition = \"SELECT 1 AS id\", {key})]\nstruct V {{ id: i32 }}"
            ))
        };
        assert_eq!(view("materialized, "), "", "{key}");
        assert!(view("").contains("is for a `materialized` view"), "{key}");
    }
}

#[test]
fn options_of_a_postgres_enum() {
    let options = |options: &str| {
        errors(&format!(
            "#[derive(PostgresEnum)]\n#[postgres_enum({options})]\nenum E {{ A }}"
        ))
    };
    assert_eq!(options("TEXT"), "");
    assert_eq!(options("Schema = \"app\""), "");
    for (keys, expected) in [
        ("txt", "did you mean `text`"),
        ("text, text", "set twice"),
        ("schema = \"\"", "cannot be empty"),
    ] {
        let errors = options(keys);
        assert!(errors.contains(expected), "{keys}: {errors}");
    }
}
