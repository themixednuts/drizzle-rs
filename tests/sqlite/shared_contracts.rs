//! Portable ORM contracts exercised by every SQLite adapter.

use drizzle::sqlite::{TransactionConfig, prelude::*};

crate::common::clauses::shared_clause_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteInsertValue);
crate::common::count::shared_count_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    TransactionConfig::Deferred
);
crate::common::crud_join::shared_crud_join_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::conditions::shared_condition_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteFromRow
);
crate::common::condition_list::shared_condition_list_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteValue,
    drizzle::sqlite::types::Integer
);
crate::common::alias::shared_alias_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::names::shared_name_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::datetime::shared_datetime_suite!(sqlite, SQLiteTable, SQLiteSchema, starts: {}, local: {}, instant: {});
crate::common::delete::shared_delete_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::delete::shared_delete_returning_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::derived::shared_derived_table_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::subquery::shared_subquery_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::expressions::shared_expression_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::foreign_keys::shared_foreign_key_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::errors::shared_error_kind_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::from_row::shared_from_row_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::get_rows::shared_get_rows_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::group_by::shared_group_by_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::group_by::shared_sort_terms_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::joins::shared_join_suite!(sqlite, SQLiteTable, SQLiteSchema, SQLiteFromRow);
crate::common::enums::shared_enum_suite!(
    sqlite, SQLiteTable, SQLiteSchema, SQLiteEnum, SQLiteFromRow,
    #[repr(i64)] { Low = 0, High = 5, Top = 6 }, {}
);
crate::common::writes::shared_write_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::writes::shared_upsert_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteIndex,
    SQLiteFromRow
);
crate::common::foreign_keys::shared_set_default_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::column_order::shared_column_order_suite!(sqlite, SQLiteTable, SQLiteSchema, returning: {});
crate::common::columns::shared_column_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteUpdateValue,
    {}
);
crate::common::comment::shared_comment_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::wrappers::shared_wrapper_type_suite!(sqlite, SQLiteTable, SQLiteSchema);
#[cfg(feature = "serde")]
crate::common::json::shared_json_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteUpdateValue,
    JSON,
    JSON
);
#[cfg(feature = "arrayvec")]
crate::common::arrayvec::shared_arrayvec_suite!(sqlite, SQLiteTable, SQLiteSchema);
// Only the bundled rusqlite build can be given SQLITE_ENABLE_MATH_FUNCTIONS
// (see .cargo/config.toml), so the math-extension contract is rusqlite-only.
#[cfg(all(
    feature = "math",
    feature = "rusqlite",
    not(any(feature = "libsql", feature = "turso"))
))]
crate::common::expressions::shared_math_extension_suite!(sqlite, SQLiteTable, SQLiteSchema);
crate::common::prepared::shared_prepared_statement_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    drizzle::sqlite::types::Integer,
    TransactionConfig::Deferred
);
crate::common::rows::shared_rows_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    TransactionConfig::Deferred
);
crate::common::transaction::shared_transaction_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    TransactionConfig::Deferred
);
crate::common::views::shared_view_suite!(
    sqlite,
    SQLiteTable,
    SQLiteSchema,
    SQLiteView,
    SQLiteFromRow
);
