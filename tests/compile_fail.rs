//! What must compile, and what must fail to compile with a useful message.
//!
//! Each suite is a directory `tests/ui/<dialect>/<topic>` with the programs
//! that compile in `pass` and those that do not in `fail`, next to the expected
//! error. To run one: `cargo test --test compile_fail <dialect>::<topic>`. Add
//! `TRYBUILD=overwrite` to record new errors.
//!
//! rustc shortens a type's path only while its name is unique among the
//! enabled features, so a suite's errors are recorded for the features named
//! here:
//!
//! - with `query`, unless the suite says `not(feature = "query")`: relational
//!   queries have their own `QueryBuilder`;
//! - with one MySQL driver where the error names `Drizzle`.

use std::path::Path;

fn run(suite: &str) {
    let directory = Path::new("tests/ui").join(suite);
    let cases = trybuild::TestCases::new();
    let [pass, fail] = ["pass", "fail"].map(|outcome| directory.join(outcome));
    assert!(pass.is_dir() || fail.is_dir(), "{suite} has no programs");
    if pass.is_dir() {
        cases.pass(pass.join("*.rs"));
    }
    if fail.is_dir() {
        cases.compile_fail(fail.join("*.rs"));
    }
}

macro_rules! suites {
    ($($dialect:ident { $($topic:ident if $condition:meta;)+ })+) => {
        $(mod $dialect {
            $(
                #[cfg($condition)]
                #[test]
                fn $topic() {
                    super::run(concat!(stringify!($dialect), "/", stringify!($topic)));
                }
            )+
        })+

        const SUITES: &[&str] = &[
            $($(concat!(stringify!($dialect), "/", stringify!($topic)),)+)+
        ];
    };
}

suites! {
    shared {
        derived_tables if all();
    }
    sqlite {
        aggregate_mixing if feature = "rusqlite";
        aggregate_propagation if feature = "rusqlite";
        aggregate_types if all(feature = "rusqlite", feature = "uuid");
        boolean_enforcement if feature = "rusqlite";
        builder if all(feature = "sqlite", not(feature = "query"));
        cast_targets if feature = "rusqlite";
        derived_tables if feature = "rusqlite";
        enum_storage if feature = "rusqlite";
        insert_select if all(feature = "sqlite", not(feature = "query"));
        join_nullability if feature = "rusqlite";
        macros if feature = "rusqlite";
        // These functions exist only with `math`.
        math if all(feature = "rusqlite", not(feature = "math"));
        mutation_scope if feature = "rusqlite";
        pagination if feature = "rusqlite";
        pragma if feature = "rusqlite";
        query_api if all(feature = "rusqlite", feature = "query");
        query_scope if all(feature = "rusqlite", not(feature = "query"));
        raw_sql if all(feature = "rusqlite", feature = "uuid");
        scalar_types if feature = "rusqlite";
        set_ops if feature = "rusqlite";
        strict_affinity if feature = "rusqlite";
        strict_decode if all(feature = "rusqlite", feature = "uuid", not(feature = "query"));
        subquery_types if feature = "rusqlite";
        update_assignments if feature = "rusqlite";
        view_query if feature = "rusqlite";
    }
    postgres {
        aggregate_propagation if feature = "postgres";
        aggregate_types if feature = "postgres";
        boolean_enforcement if feature = "postgres";
        builder if all(feature = "postgres", not(feature = "query"));
        cast_targets if feature = "postgres";
        derived_tables if all(feature = "postgres", not(feature = "query"));
        enum_storage if feature = "postgres";
        insert_select if all(feature = "postgres", not(feature = "query"));
        join_nullability if all(feature = "postgres", feature = "uuid");
        macros if feature = "postgres";
        mutation_scope if feature = "postgres-sync";
        no_widening if feature = "postgres";
        operators if all(feature = "postgres", feature = "serde");
        query_api if all(feature = "postgres", feature = "query", feature = "uuid");
        query_scope if all(feature = "postgres-sync", not(feature = "query"));
        scalar_types if feature = "postgres";
        set_ops if all(feature = "postgres", feature = "uuid");
        setting if feature = "postgres-sync";
        update_assignments if feature = "postgres";
    }
    mysql {
        builder if all(feature = "mysql", not(feature = "query"));
        derived_tables if all(feature = "mysql", not(feature = "query"));
        insert_select if all(feature = "mysql", not(feature = "query"));
        macros if all(feature = "mysql", not(feature = "query"));
        query_scope if all(feature = "mysql-sync", not(feature = "query"));
        update_assignments if feature = "mysql";
        variable if all(feature = "mysql-async", not(feature = "mysql-sync"));
    }
}

/// A directory without an entry above would never run.
#[test]
fn every_directory_is_a_suite() {
    let entries = |path: &Path| {
        std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>()
    };
    let root = Path::new("tests/ui");
    let mut directories: Vec<String> = entries(root)
        .iter()
        .flat_map(|dialect| {
            entries(&root.join(dialect))
                .into_iter()
                .map(move |topic| format!("{dialect}/{topic}"))
        })
        .collect();
    directories.sort_unstable();
    let mut suites = SUITES.to_vec();
    suites.sort_unstable();
    assert_eq!(directories, suites);
}
