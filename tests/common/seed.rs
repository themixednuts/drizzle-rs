use drizzle_seed::{Generator, RngCore, SeedError, SeedValue};

#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Param>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Integer(i128),
    Text(String),
    Other(String),
}

#[derive(Clone, Copy, Debug)]
pub enum NameGenerator {
    Inferred,
    Email,
    Constant,
    Column,
}

#[derive(Clone, Copy, Debug)]
pub struct SimpleOptions {
    pub seed: u64,
    pub count: Option<usize>,
    pub default_count: Option<usize>,
    pub max_params: Option<usize>,
    pub name_generator: NameGenerator,
}

impl Default for SimpleOptions {
    fn default() -> Self {
        Self {
            seed: 42,
            count: Some(5),
            default_count: None,
            max_params: None,
            name_generator: NameGenerator::Inferred,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RelatedOptions {
    pub seed: u64,
    pub parent_count: Option<usize>,
    pub child_count: Option<usize>,
    pub children_per_parent: Option<usize>,
    pub skip_parent: bool,
    pub skip_child: bool,
}

impl Default for RelatedOptions {
    fn default() -> Self {
        Self {
            seed: 42,
            parent_count: Some(3),
            child_count: Some(10),
            children_per_parent: None,
            skip_parent: false,
            skip_child: false,
        }
    }
}

pub trait SeedContract {
    fn simple(options: SimpleOptions) -> Vec<Statement>;
    fn related(options: RelatedOptions) -> Vec<Statement>;
    fn composite(parents: usize, children_per_parent: usize) -> Vec<Statement>;
    fn reset_related() -> Vec<String>;
    fn reset_self_referential() -> Vec<String>;
    fn parameter_limit_error() -> SeedError;
    fn unsafe_reset_error() -> SeedError;
    fn all_tables(seed: u64, count: usize) -> Vec<Statement>;
    fn profiles(seed: u64, count: usize) -> Vec<Statement>;
}

pub struct ConstantName;

impl Generator for ConstantName {
    fn generate(&self, _rng: &mut dyn RngCore, _index: usize, _sql_type: &str) -> SeedValue {
        SeedValue::Text("FIXED".to_string())
    }

    fn name(&self) -> &'static str {
        "ConstantName"
    }
}

pub fn assert_simple_generation<C: SeedContract>() {
    let statements = C::simple(SimpleOptions::default());

    assert_eq!(statements.len(), 1);
    let statement = &statements[0];
    assert_insert_for(&statement.sql, "seed_simple");
    assert_eq!(row_count(&statement.sql), 5);
    assert_eq!(statement.params.len(), 10);

    let ids = statement
        .params
        .iter()
        .step_by(2)
        .map(integer)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);

    assert!(
        statement
            .params
            .iter()
            .skip(1)
            .step_by(2)
            .all(|param| { matches!(param, Param::Text(value) if !value.is_empty()) })
    );
}

pub fn assert_configuration_overrides<C: SeedContract>() {
    for name_generator in [
        NameGenerator::Email,
        NameGenerator::Constant,
        NameGenerator::Column,
    ] {
        let statements = C::simple(SimpleOptions {
            count: Some(4),
            name_generator,
            ..SimpleOptions::default()
        });
        let names = statements[0]
            .params
            .iter()
            .skip(1)
            .step_by(2)
            .map(text)
            .collect::<Vec<_>>();

        match name_generator {
            NameGenerator::Email => assert!(
                names
                    .iter()
                    .all(|name| name.contains('@') && name.contains('.'))
            ),
            NameGenerator::Constant => assert_eq!(names, vec!["FIXED"; 4]),
            NameGenerator::Column => assert!(names.iter().all(|name| !name.is_empty())),
            NameGenerator::Inferred => unreachable!(),
        }
    }
}

pub fn assert_determinism<C: SeedContract>() {
    let options = SimpleOptions {
        seed: 123,
        count: Some(20),
        ..SimpleOptions::default()
    };
    assert_eq!(C::simple(options), C::simple(options));

    let first = C::simple(SimpleOptions {
        seed: 1,
        count: Some(10),
        ..SimpleOptions::default()
    });
    let second = C::simple(SimpleOptions {
        seed: 2,
        count: Some(10),
        ..SimpleOptions::default()
    });
    assert_ne!(first[0].params, second[0].params);
}

pub fn assert_count_defaults_and_batching<C: SeedContract>() {
    assert!(
        C::simple(SimpleOptions {
            count: Some(0),
            ..SimpleOptions::default()
        })
        .is_empty()
    );

    let default_count = C::simple(SimpleOptions {
        count: None,
        default_count: Some(7),
        ..SimpleOptions::default()
    });
    assert_eq!(row_count(&default_count[0].sql), 7);

    let batches = C::simple(SimpleOptions {
        count: Some(10),
        max_params: Some(4),
        ..SimpleOptions::default()
    });
    assert_eq!(batches.len(), 5);
    assert!(batches.iter().all(|statement| statement.params.len() <= 4));
}

pub fn assert_relations<C: SeedContract>() {
    let statements = C::related(RelatedOptions::default());
    let parent_index = table_index(&statements, "seed_parent");
    let child_index = table_index(&statements, "seed_child");
    assert!(parent_index < child_index);

    let child = &statements[child_index];
    let parent_ids = child
        .params
        .iter()
        .skip(1)
        .step_by(3)
        .map(integer)
        .collect::<Vec<_>>();
    assert!(parent_ids.iter().all(|id| (1..=3).contains(id)));

    let grouped = C::related(RelatedOptions {
        parent_count: Some(3),
        child_count: None,
        children_per_parent: Some(2),
        ..RelatedOptions::default()
    });
    let child = &grouped[table_index(&grouped, "seed_child")];
    assert_eq!(row_count(&child.sql), 6);
    assert_eq!(
        child
            .params
            .iter()
            .skip(1)
            .step_by(3)
            .map(integer)
            .collect::<Vec<_>>(),
        vec![1, 1, 2, 2, 3, 3]
    );

    let derived = C::related(RelatedOptions {
        parent_count: Some(4),
        child_count: None,
        ..RelatedOptions::default()
    });
    let child = &derived[table_index(&derived, "seed_child")];
    assert_eq!(row_count(&child.sql), 4);
}

pub fn assert_composite_relations<C: SeedContract>() {
    let statements = C::composite(3, 2);
    let child = &statements[table_index(&statements, "seed_pair_child")];
    let pairs: Vec<(i128, i128)> = child
        .params
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[_, a, b]| (integer(a), integer(b)))
        .collect();
    assert_eq!(pairs, [(1, 1), (1, 1), (2, 2), (2, 2), (3, 3), (3, 3)]);
}

pub fn assert_reset_order<C: SeedContract>() {
    let statements = C::reset_related();
    assert_eq!(statements.len(), 2);
    assert!(statements[0].starts_with("DELETE FROM"));
    assert!(statements[0].contains("seed_child"));
    assert!(statements[1].starts_with("DELETE FROM"));
    assert!(statements[1].contains("seed_parent"));
}

pub fn assert_nullable_self_reference_reset<C: SeedContract>() {
    let statements = C::reset_self_referential();
    assert_eq!(statements.len(), 2);
    assert!(statements[0].starts_with("UPDATE"));
    assert!(statements[0].contains("parent_id"));
    assert!(statements[0].contains("NULL"));
    assert!(statements[1].starts_with("DELETE FROM"));
}

pub fn assert_public_error_paths<C: SeedContract>() {
    assert!(matches!(
        C::parameter_limit_error(),
        SeedError::ParameterLimitTooLow {
            required: 2,
            limit: 1,
            ..
        }
    ));
    assert!(matches!(
        C::unsafe_reset_error(),
        SeedError::UnsafeResetSelection { .. }
    ));
}

pub fn assert_table_selection<C: SeedContract>() {
    let without_parent = C::related(RelatedOptions {
        parent_count: None,
        child_count: Some(2),
        skip_parent: true,
        ..RelatedOptions::default()
    });
    assert!(!has_table(&without_parent, "seed_parent"));
    assert!(has_table(&without_parent, "seed_child"));

    let without_child = C::related(RelatedOptions {
        parent_count: Some(3),
        child_count: None,
        skip_child: true,
        ..RelatedOptions::default()
    });
    assert!(has_table(&without_child, "seed_parent"));
    assert!(!has_table(&without_child, "seed_child"));

    let all = C::all_tables(7, 2);
    for table in ["seed_simple", "seed_parent", "seed_child", "seed_profile"] {
        assert!(has_table(&all, table), "missing INSERT for {table}");
    }
    assert!(table_index(&all, "seed_parent") < table_index(&all, "seed_child"));
}

pub fn assert_inferred_generators<C: SeedContract>() {
    let statements = C::profiles(42, 10);
    let statement = &statements[0];
    for column in ["id", "email", "name", "description"] {
        assert!(statement.sql.contains(column), "missing column {column}");
    }

    let emails = statement
        .params
        .iter()
        .filter_map(|param| match param {
            Param::Text(value) if value.contains('@') && value.contains('.') => Some(value),
            _ => None,
        })
        .count();
    assert!(emails > 0);
}

fn assert_insert_for(sql: &str, table: &str) {
    assert!(sql.starts_with("INSERT INTO"));
    assert!(sql.contains(table));
    assert!(sql.contains("VALUES"));
}

fn row_count(sql: &str) -> usize {
    let values = sql
        .split_once("VALUES ")
        .unwrap_or_else(|| panic!("missing VALUES clause in {sql}"))
        .1;
    values.matches('(').count()
}

fn table_index(statements: &[Statement], table: &str) -> usize {
    statements
        .iter()
        .position(|statement| statement.sql.contains(table))
        .unwrap_or_else(|| panic!("missing INSERT for {table}"))
}

fn has_table(statements: &[Statement], table: &str) -> bool {
    statements
        .iter()
        .any(|statement| statement.sql.contains(table))
}

fn integer(param: &Param) -> i128 {
    let Param::Integer(value) = param else {
        panic!("expected integer parameter, got {param:?}");
    };
    *value
}

fn text(param: &Param) -> &str {
    let Param::Text(value) = param else {
        panic!("expected text parameter, got {param:?}");
    };
    value
}

/// The tables, the [`SeedContract`] and its tests for one dialect.
/// `$param` turns a bound value of the dialect into a [`Param`].
macro_rules! shared_seed_suite {
    ($dialect:ident, $table:ident, $schema:ident, $param:path) => {
        mod shared_seed {
            use super::*;
            use $crate::common::seed::{
                ConstantName, NameGenerator, RelatedOptions, SeedContract, SimpleOptions,
                Statement,
            };
            use drizzle_seed::{GeneratorKind, SeedConfig, SeedError};

            #[$table(NAME = "seed_simple")]
            pub struct Simple {
                #[column(PRIMARY)]
                id: i32,
                name: String,
            }

            #[$table(NAME = "seed_parent")]
            pub struct Parent {
                #[column(PRIMARY)]
                id: i32,
                name: String,
            }

            #[$table(NAME = "seed_child")]
            pub struct Child {
                #[column(PRIMARY)]
                id: i32,
                #[column(REFERENCES = Parent::id)]
                parent_id: i32,
                value: String,
            }

            #[$table(NAME = "seed_profile")]
            pub struct Profile {
                #[column(PRIMARY)]
                id: i32,
                email: String,
                name: String,
                description: String,
            }

            #[$table(NAME = "seed_self_reference")]
            pub struct Node {
                #[column(PRIMARY)]
                id: i32,
                #[column(REFERENCES = Node::id)]
                parent_id: Option<i32>,
            }

            #[$table(NAME = "seed_pair_parent")]
            pub struct PairParent {
                #[column(PRIMARY)]
                a: i32,
                #[column(PRIMARY)]
                b: i32,
            }

            #[$table(
                NAME = "seed_pair_child",
                FOREIGN_KEY(columns(parent_a, parent_b), references(PairParent, a, b))
            )]
            pub struct PairChild {
                #[column(PRIMARY)]
                id: i32,
                parent_a: i32,
                parent_b: i32,
            }

            #[derive($schema)]
            pub struct SimpleSchema {
                pub simple: Simple,
            }

            #[derive($schema)]
            pub struct RelatedSchema {
                pub parent: Parent,
                pub child: Child,
            }

            #[derive($schema)]
            pub struct ProfileSchema {
                profile: Profile,
            }

            #[derive($schema)]
            pub struct AllSchema {
                simple: Simple,
                parent: Parent,
                child: Child,
                profile: Profile,
            }

            #[derive($schema)]
            pub struct NodeSchema {
                nodes: Node,
            }

            #[derive($schema)]
            pub struct PairSchema {
                parent: PairParent,
                child: PairChild,
            }

            pub struct Contract;

            /// The bound statements of `$config`, without the dialect's types.
            macro_rules! statements {
                ($config:expr) => {
                    $config
                        .generate()
                        .map(|statement| {
                            let (sql, params) = statement.build();
                            let params = params.into_iter().map($param).collect();
                            Statement { sql, params }
                        })
                        .collect()
                };
            }

            /// The SQL that empties the tables of a schema.
            macro_rules! reset {
                ($of:expr) => {
                    SeedConfig::$dialect(&$of)
                        .reset_plan()
                        .unwrap()
                        .into_iter()
                        .map(|statement| statement.sql())
                        .collect()
                };
            }

            impl SeedContract for Contract {
                fn simple(options: SimpleOptions) -> Vec<Statement> {
                    let schema = SimpleSchema::new();
                    let mut config = SeedConfig::$dialect(&schema).seed(options.seed);
                    if let Some(count) = options.count {
                        config = config.count(&schema.simple, count);
                    }
                    if let Some(count) = options.default_count {
                        config = config.default_count(count);
                    }
                    if let Some(max_params) = options.max_params {
                        config = config.max_params(max_params);
                    }
                    config = match options.name_generator {
                        NameGenerator::Inferred => config,
                        NameGenerator::Email => config.kind(&Simple::name, GeneratorKind::Email),
                        NameGenerator::Constant => config.generator(&Simple::name, ConstantName),
                        NameGenerator::Column => config.generator(&Simple::name, &Simple::name),
                    };
                    statements!(config)
                }

                fn related(options: RelatedOptions) -> Vec<Statement> {
                    let schema = RelatedSchema::new();
                    let mut config = SeedConfig::$dialect(&schema).seed(options.seed);
                    if let Some(count) = options.parent_count {
                        config = config.count(&schema.parent, count);
                    }
                    if let Some(count) = options.child_count {
                        config = config.count(&schema.child, count);
                    }
                    if let Some(count) = options.children_per_parent {
                        config = config.relation(&schema.parent, &schema.child, count);
                    }
                    if options.skip_parent {
                        config = config.skip(&schema.parent);
                    }
                    if options.skip_child {
                        config = config.skip(&schema.child);
                    }
                    statements!(config)
                }

                fn composite(parents: usize, children_per_parent: usize) -> Vec<Statement> {
                    let schema = PairSchema::new();
                    statements!(
                        SeedConfig::$dialect(&schema)
                            .count(&schema.parent, parents)
                            .relation(&schema.parent, &schema.child, children_per_parent)
                    )
                }

                fn reset_related() -> Vec<String> {
                    reset!(RelatedSchema::new())
                }

                fn reset_self_referential() -> Vec<String> {
                    reset!(NodeSchema::new())
                }

                fn parameter_limit_error() -> SeedError {
                    let schema = SimpleSchema::new();
                    SeedConfig::$dialect(&schema)
                        .count(&schema.simple, 1)
                        .max_params(1)
                        .try_generate()
                        .find_map(Result::err)
                        .unwrap()
                }

                fn unsafe_reset_error() -> SeedError {
                    let schema = RelatedSchema::new();
                    SeedConfig::$dialect(&schema)
                        .skip(&schema.child)
                        .reset_plan()
                        .unwrap_err()
                }

                fn all_tables(seed: u64, count: usize) -> Vec<Statement> {
                    let schema = AllSchema::new();
                    statements!(
                        SeedConfig::$dialect(&schema)
                            .seed(seed)
                            .default_count(count)
                    )
                }

                fn profiles(seed: u64, count: usize) -> Vec<Statement> {
                    let schema = ProfileSchema::new();
                    statements!(
                        SeedConfig::$dialect(&schema)
                            .seed(seed)
                            .count(&schema.profile, count)
                    )
                }
            }

            $crate::common::seed::seed_contract_tests!(Contract);

            #[test]
            fn statements_come_table_by_table_and_stop_at_an_error() {
                let schema = RelatedSchema::new();
                let config = SeedConfig::$dialect(&schema)
                    .count(&schema.parent, 3)
                    .count(&schema.child, 2);
                let tables: Vec<String> = config
                    .generate()
                    .map(|statement| statement.table().to_string())
                    .collect();
                assert_eq!(tables, ["seed_parent", "seed_child"]);

                let config = SeedConfig::$dialect(&schema)
                    .count(&schema.parent, 0)
                    .count(&schema.child, 2);
                let mut statements = config.try_generate();
                assert!(matches!(
                    statements.next(),
                    Some(Err(SeedError::MissingParentRows { .. }))
                ));
                assert!(statements.next().is_none());
            }

            #[test]
            fn rows_are_not_split_by_the_parameter_limit() {
                let schema = SimpleSchema::new();
                let tables = SeedConfig::$dialect(&schema)
                    .count(&schema.simple, 10)
                    .max_params(4)
                    .try_generate_rows()
                    .expect("rows");
                assert_eq!(tables.len(), 1);
                assert_eq!(tables[0].rows.len(), 10);
            }

            #[test]
            fn rows_hold_the_values_the_statements_bind() {
                use drizzle_seed::SeedValue;
                use $crate::common::seed::Param;

                let schema = RelatedSchema::new();
                let config = SeedConfig::$dialect(&schema)
                    .seed(5)
                    .count(&schema.parent, 3)
                    .relation(&schema.parent, &schema.child, 2);
                let tables = config.try_generate_rows().unwrap();
                let names: Vec<&str> = tables.iter().map(|rows| rows.table).collect();
                assert_eq!(names, ["seed_parent", "seed_child"]);
                assert_eq!(tables[0].columns, ["id", "name"]);
                assert_eq!(tables[1].rows.len(), 6);

                let statements: Vec<Statement> = statements!(config);
                let bound: Vec<Param> = statements.into_iter().flat_map(|s| s.params).collect();
                let values: Vec<Param> = tables
                    .iter()
                    .flat_map(|table| table.rows.iter().flatten())
                    .map(|value| match value {
                        SeedValue::Integer(value) => Param::Integer(i128::from(*value)),
                        SeedValue::Text(value) => Param::Text(value.clone()),
                        other => Param::Other(format!("{other:?}")),
                    })
                    .collect();
                assert_eq!(bound, values);
            }

            #[test]
            fn a_generator_can_be_built_from_combinators() {
                use drizzle_seed::generators::{self, GeneratorExt};
                use $crate::common::seed::Param;

                let schema = SimpleSchema::new();
                let statements: Vec<Statement> = statements!(
                    SeedConfig::$dialect(&schema)
                        .count(&schema.simple, 4)
                        .generator(
                            &schema.simple.name,
                            generators::one_of(["ada", "grace"]).nullable(0.0),
                        )
                );
                let names: Vec<&Param> = statements[0].params.iter().skip(1).step_by(2).collect();
                assert_eq!(names.len(), 4);
                assert!(names.iter().all(
                    |name| matches!(name, Param::Text(text) if text == "ada" || text == "grace")
                ));
            }
        }
    };
}

pub(crate) use shared_seed_suite;

macro_rules! seed_contract_tests {
    ($contract:ty) => {
        #[test]
        fn simple_generation() {
            $crate::common::seed::assert_simple_generation::<$contract>();
        }

        #[test]
        fn configuration_overrides() {
            $crate::common::seed::assert_configuration_overrides::<$contract>();
        }

        #[test]
        fn is_deterministic() {
            $crate::common::seed::assert_determinism::<$contract>();
        }

        #[test]
        fn count_defaults_and_batching() {
            $crate::common::seed::assert_count_defaults_and_batching::<$contract>();
        }

        #[test]
        fn relations() {
            $crate::common::seed::assert_relations::<$contract>();
        }

        #[test]
        fn composite_relations() {
            $crate::common::seed::assert_composite_relations::<$contract>();
        }

        #[test]
        fn reset_deletes_children_before_parents() {
            $crate::common::seed::assert_reset_order::<$contract>();
        }

        #[test]
        fn reset_clears_nullable_self_references() {
            $crate::common::seed::assert_nullable_self_reference_reset::<$contract>();
        }

        #[test]
        fn public_error_paths_are_typed() {
            $crate::common::seed::assert_public_error_paths::<$contract>();
        }

        #[test]
        fn table_selection() {
            $crate::common::seed::assert_table_selection::<$contract>();
        }

        #[test]
        fn inferred_generators() {
            $crate::common::seed::assert_inferred_generators::<$contract>();
        }
    };
}

pub(crate) use seed_contract_tests;
