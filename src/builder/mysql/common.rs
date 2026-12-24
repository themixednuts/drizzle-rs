//! The query builder attached to a MySQL handle or transaction. See
//! [`attached`](crate::builder::attached).

#![allow(clippy::type_complexity)]

use core::marker::PhantomData;

use crate::builder::attached::attached_builder;
use drizzle_core::builder::{
    InsertIgnoreSet, InsertInitial, InsertValuesSet, IntoSelectQuery, SelectFromSet,
};
use drizzle_core::expr::ExprSources;
use drizzle_core::scope::{RowSources, SourcesIn};
use drizzle_core::{Cons, Nil, PaginationArg, ToSQL};
use drizzle_mysql::builder::{
    DeleteLimitSet, DeleteOrderSet, DeleteWhereSet, InsertOnDuplicateKeyUpdateSet, SelectBuilder,
    SelectIndexHintSet, UpdateLimitSet, UpdateOrderSet, UpdateWhereSet,
};
use drizzle_mysql::common::MySQLSchemaType;
use drizzle_mysql::index_hint::{ForceIndex, IgnoreIndex, IndexHintList, UseIndex};
use drizzle_mysql::traits::MySQLTable;
use drizzle_mysql::values::MySQLValue;

attached_builder! {
    /// A query being built against a MySQL `Drizzle` handle or transaction.
    ///
    /// Start one with `select`, `insert`, `update`, or `delete`, chain clauses,
    /// then run it with the adapter's `.execute()`, `.all()`, `.get()`, or
    /// `.rows()`. Each clause method is only available where it is valid SQL.
    /// The builder implements `ToSQL`, so `.to_sql().sql()` shows the SQL it
    /// will run.
    MySQLValue
}

drizzle_core::state_traits!(in drizzle_mysql::builder::select; [Kind] SelectIndexHintSet<Kind>);

drizzle_core::builder_methods! {
    (Attached attached ['db, 'q, Runner] 'q MySQLValue<'q>; MySQLSchemaType)
    start;
    comments;
    from;
    joins;
    lateral_joins;
    r#where;
    group_by;
    having;
    order_by;
    limit;
    offset;
    set_operations;
    all_set_operations;
    locks;
    alias;
    insert_rows;
    insert_ignore_rows;
    insert_columns_rows;
    update_set;
    update_where;
    delete_where;
}

macro_rules! index_hint_methods {
    ($($(#[$doc:meta])* $name:ident $Kind:ident;)+) => {
        impl<'db, 'q, Runner, Schema, T, M, R, G>
            Attached<'db, 'q, Runner, Schema, SelectFromSet, T, M, R, G>
        where
            T: MySQLTable<'q>,
        {
            $(
                $(#[$doc])*
                pub fn $name<Indexes>(
                    self,
                    indexes: Indexes,
                ) -> Attached<'db, 'q, Runner, Schema, SelectIndexHintSet<$Kind>, T, M, R, G>
                where
                    Indexes: IndexHintList<'q, T>,
                {
                    self.map(|builder| builder.$name(indexes))
                }
            )+
        }
    };
}

index_hint_methods! {
    /// Adds `USE INDEX (..)` to the FROM table: MySQL only considers these
    /// indexes.
    ///
    /// Pass one `#[MySQLIndex]` index of this table, or a tuple of them. Only
    /// one hint can be added, right after `from`. To hint a joined table, use
    /// [`MySQLIndexHintExt`](drizzle_mysql::index_hint::MySQLIndexHintExt).
    use_index UseIndex;
    /// Adds `FORCE INDEX (..)` to the FROM table: MySQL scans the table only if
    /// none of these indexes can be used. See [`use_index`](Self::use_index).
    force_index ForceIndex;
    /// Adds `IGNORE INDEX (..)` to the FROM table: MySQL does not use these
    /// indexes. See [`use_index`](Self::use_index).
    ignore_index IgnoreIndex;
}

impl<'db, 'q, Runner, Schema, Table> Attached<'db, 'q, Runner, Schema, InsertInitial, Table> {
    /// Makes this an `INSERT IGNORE`, which skips rows that would duplicate a
    /// primary or unique key instead of failing (MySQL also downgrades some
    /// other errors to warnings).
    pub fn ignore(self) -> Attached<'db, 'q, Runner, Schema, InsertIgnoreSet, Table> {
        self.map(|builder| builder.ignore())
    }
}

impl<'db, 'q, Runner, Schema, Table> Attached<'db, 'q, Runner, Schema, InsertValuesSet, Table>
where
    Table: MySQLTable<'q>,
{
    /// Adds `ON DUPLICATE KEY UPDATE`, which updates the existing row when the
    /// new one would duplicate any primary or unique key.
    ///
    /// `values` is the table's `Update*` model. MySQL picks the conflicting key
    /// itself, so there is no conflict target.
    pub fn on_duplicate_key_update(
        self,
        values: Table::Update,
    ) -> Attached<'db, 'q, Runner, Schema, InsertOnDuplicateKeyUpdateSet, Table> {
        self.map(|builder| builder.on_duplicate_key_update(values))
    }
}

/// The ORDER BY and LIMIT of an UPDATE or DELETE.
macro_rules! ordered_change {
    ($Where:ident, $Order:ident, $Limit:ident) => {
        impl<'db, 'q, Runner, Schema, Table> Attached<'db, 'q, Runner, Schema, $Where, Table> {
            /// Adds an `ORDER BY`, which decides which rows a following
            /// `.limit(..)` reaches.
            ///
            /// Only columns of the changed table may be used.
            pub fn order_by<O, ScopeProof>(
                self,
                order: O,
            ) -> Attached<'db, 'q, Runner, Schema, $Order, Table>
            where
                O: ToSQL<'q, MySQLValue<'q>> + ExprSources,
                O::Sources: RowSources + SourcesIn<Cons<Table, Nil>, ScopeProof>,
            {
                self.map(|builder| builder.order_by(order))
            }
        }

        ordered_change!(@limit $Where, $Limit);
        ordered_change!(@limit $Order, $Limit);
    };
    (@limit $State:ident, $Limit:ident) => {
        impl<'db, 'q, Runner, Schema, Table> Attached<'db, 'q, Runner, Schema, $State, Table> {
            /// Changes at most `limit` rows (`LIMIT ?`).
            pub fn limit<P>(self, limit: P) -> Attached<'db, 'q, Runner, Schema, $Limit, Table>
            where
                P: PaginationArg<'q, MySQLValue<'q>>,
            {
                self.map(|builder| builder.limit(limit))
            }
        }
    };
}

ordered_change!(UpdateWhereSet, UpdateOrderSet, UpdateLimitSet);
ordered_change!(DeleteWhereSet, DeleteOrderSet, DeleteLimitSet);

/// Writes the methods of a handle or transaction that start a query.
macro_rules! mysql_start_methods {
    ($runner:ty; [$($receiver:tt)+] $this:ident) => {
        $crate::builder::attached::start_methods! {
            (mysql, drizzle_mysql, MySQLValue, MySQLSchemaType);
            $runner; [$($receiver)+] $this
        }
    };
}
pub(crate) use mysql_start_methods;
