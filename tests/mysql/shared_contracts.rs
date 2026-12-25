//! Portable ORM contracts exercised by both MySQL adapters.

use drizzle::mysql::prelude::*;

crate::common::clauses::shared_clause_suite!(mysql, MySQLTable, MySQLSchema, MySQLInsertValue);
crate::common::crud_join::shared_crud_join_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::crud_join::shared_bag_set_operation_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::conditions::shared_condition_suite!(mysql, MySQLTable, MySQLSchema, MySQLFromRow);
crate::common::condition_list::shared_condition_list_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    MySQLValue,
    drizzle::mysql::types::Boolean
);
crate::common::alias::shared_alias_suite!(mysql, MySQLTable, MySQLSchema, MySQLFromRow);
crate::common::names::shared_name_suite!(mysql, MySQLTable, MySQLSchema, MySQLFromRow);
crate::common::delete::shared_delete_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::derived::shared_derived_table_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::subquery::shared_subquery_suite!(mysql, MySQLTable, MySQLSchema, MySQLFromRow);
crate::common::expressions::shared_expression_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::foreign_keys::shared_foreign_key_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::errors::shared_error_kind_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::get_rows::shared_get_rows_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::group_by::shared_group_by_suite!(mysql, MySQLTable, MySQLSchema, MySQLFromRow);
crate::common::comment::shared_comment_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::wrappers::shared_wrapper_type_suite!(mysql, MySQLTable, MySQLSchema);
#[cfg(feature = "serde")]
crate::common::json::shared_json_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    MySQLUpdateValue,
    JSON,
    JSON
);
#[cfg(feature = "arrayvec")]
crate::common::arrayvec::shared_arrayvec_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::expressions::shared_math_extension_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::derived::shared_lateral_derived_table_suite!(mysql, MySQLTable, MySQLSchema);
crate::common::prepared::shared_prepared_statement_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    drizzle::mysql::types::Int,
    TransactionConfig::default()
);
crate::common::rows::shared_rows_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    TransactionConfig::default()
);
crate::common::transaction::shared_transaction_suite!(
    mysql,
    MySQLTable,
    MySQLSchema,
    TransactionConfig::default()
);
