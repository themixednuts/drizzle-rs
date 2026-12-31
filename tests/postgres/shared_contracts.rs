//! Portable ORM contracts exercised by every PostgreSQL adapter.

use drizzle::postgres::TransactionConfig;
use drizzle::postgres::prelude::*;

crate::common::clauses::shared_clause_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresInsertValue
);
crate::common::count::shared_count_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    TransactionConfig::default()
);
crate::common::crud_join::shared_crud_join_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::crud_join::shared_bag_set_operation_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::conditions::shared_condition_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow
);
crate::common::condition_list::shared_condition_list_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresValue,
    drizzle::postgres::types::Boolean
);
crate::common::alias::shared_alias_suite!(postgres, PostgresTable, PostgresSchema, PostgresFromRow);
crate::common::names::shared_name_suite!(postgres, PostgresTable, PostgresSchema, PostgresFromRow);
crate::common::datetime::shared_datetime_suite!(postgres, PostgresTable, PostgresSchema, starts: {}, local: {}, instant: {});
crate::common::delete::shared_delete_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::delete::shared_delete_returning_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::derived::shared_derived_table_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::subquery::shared_subquery_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow
);
crate::common::expressions::shared_expression_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::foreign_keys::shared_foreign_key_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::errors::shared_error_kind_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::from_row::shared_from_row_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow
);
crate::common::get_rows::shared_get_rows_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow
);
crate::common::group_by::shared_group_by_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow
);
crate::common::group_by::shared_sort_terms_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::joins::shared_join_suite!(postgres, PostgresTable, PostgresSchema, PostgresFromRow);
crate::common::enums::shared_enum_suite!(
    postgres, PostgresTable, PostgresSchema, PostgresEnum, PostgresFromRow,
    #[repr(i64)] { Low = 0, High = 5, Top = 6 }, { role: UserRole, }
);
crate::common::writes::shared_write_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::writes::shared_upsert_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresIndex,
    PostgresFromRow
);
crate::common::foreign_keys::shared_set_default_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::column_order::shared_column_order_suite!(postgres, PostgresTable, PostgresSchema, returning: {});
crate::common::columns::shared_column_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresUpdateValue,
    {}
);
crate::common::comment::shared_comment_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::wrappers::shared_wrapper_type_suite!(postgres, PostgresTable, PostgresSchema);
// `json` columns hold the plain payloads; PostgreSQL defines `=` only for
// `jsonb`, so the compared column is `jsonb`.
#[cfg(feature = "serde")]
crate::common::json::shared_json_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresUpdateValue,
    JSON,
    JSONB
);
#[cfg(feature = "arrayvec")]
crate::common::arrayvec::shared_arrayvec_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::expressions::shared_math_extension_suite!(postgres, PostgresTable, PostgresSchema);
crate::common::derived::shared_lateral_derived_table_suite!(
    postgres,
    PostgresTable,
    PostgresSchema
);
crate::common::prepared::shared_prepared_statement_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    drizzle::postgres::types::Int4,
    TransactionConfig::default()
);
crate::common::rows::shared_rows_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    TransactionConfig::default()
);
crate::common::transaction::shared_transaction_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    TransactionConfig::default()
);
crate::common::views::shared_view_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresView,
    PostgresFromRow
);
