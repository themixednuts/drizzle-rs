//! The query builder attached to a PostgreSQL handle or transaction. See
//! [`attached`](crate::builder::attached).

#![allow(clippy::type_complexity)]

use core::marker::PhantomData;

use crate::builder::attached::{attached_builder, attached_on_conflict};
use drizzle_core::builder::{
    CTEInit, ConflictConstraint, InsertDoUpdateSet, InsertOnConflictSet, InsertValuesSet,
    IntoSelectQuery, SelectInitial,
};
use drizzle_core::expr::ExprSources;
use drizzle_core::row::DistinctOnRows;
use drizzle_core::{ConflictTarget, IntoSelectTarget, NamedConstraint, ToSQL};
use drizzle_postgres::builder::{
    OnConflictBuilder, insert::PostgresOnConflictOutput, select::SelectBuilder,
};
use drizzle_postgres::common::PostgresSchemaType;
use drizzle_postgres::values::PostgresValue;

attached_builder! {
    /// A query being built against a PostgreSQL `Drizzle` handle or
    /// transaction.
    ///
    /// Start one with `select`, `insert`, `update`, or `delete` on the handle,
    /// chain clauses, then run it with the driver's `.execute()`, `.all()`,
    /// `.get()`, or `.rows()`. Each clause method is only available where it is
    /// valid SQL (for example, `.having()` only after `.group_by()`). The
    /// builder implements `ToSQL`, so `.to_sql().sql()` shows the SQL it will
    /// run.
    PostgresValue
}

drizzle_core::state_traits!(in drizzle_postgres::builder::select;);

drizzle_core::builder_methods! {
    (Attached attached ['db, 'q, Runner] 'q PostgresValue<'q>; PostgresSchemaType)
    start;
    start_insert;
    comments;
    from;
    joins;
    full_joins;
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
    key_locks;
    alias;
    insert_rows;
    insert_columns_rows;
    upsert_where;
    update_set;
    update_where;
    update_from;
    delete_where;
    returning;
}

impl<'db, 'q, Runner, Schema> Attached<'db, 'q, Runner, Schema, CTEInit> {
    /// Starts the `SELECT DISTINCT ON (on) ...` that follows the `WITH`
    /// clause.
    pub fn select_distinct_on<On, Columns>(
        self,
        on: On,
        columns: Columns,
    ) -> Attached<
        'db,
        'q,
        Runner,
        Schema,
        SelectInitial,
        (),
        Columns::Marker,
        (),
        DistinctOnRows<On::Sources>,
    >
    where
        On: ToSQL<'q, PostgresValue<'q>> + ExprSources,
        Columns: ToSQL<'q, PostgresValue<'q>> + IntoSelectTarget,
    {
        self.map(|builder| builder.select_distinct_on(on, columns))
    }
}

attached_on_conflict! {
    PostgresValue, PostgresSchemaType, PostgresOnConflictOutput;
    on_conflict;
    on_conflict_do_nothing;
    do_nothing;
    do_update;
}

impl<'db, 'q, Runner, Schema, Table> Attached<'db, 'q, Runner, Schema, InsertValuesSet, Table> {
    /// Starts `ON CONFLICT ON CONSTRAINT name`, for rows that would violate
    /// the unique constraint `target`.
    ///
    /// The target is a unique column or a named unique constraint. For a
    /// unique index, use [`on_conflict`](Self::on_conflict). Finish with
    /// `do_nothing` or `do_update`.
    pub fn on_conflict_on_constraint<Target: NamedConstraint<Table>>(
        self,
        target: Target,
    ) -> DrizzleOnConflictBuilder<
        'db,
        Runner,
        OnConflictBuilder<'q, Schema, Table, ConflictConstraint>,
    > {
        DrizzleOnConflictBuilder::new(self.runner, self.builder.on_conflict_on_constraint(target))
    }
}

/// Writes the methods of a handle or transaction that start a query.
macro_rules! postgres_start_methods {
    ($runner:ty) => {
        $crate::builder::attached::start_methods! {
            (postgres, drizzle_postgres, PostgresValue, PostgresSchemaType);
            $runner; [&'db self] self
        }

        /// Starts a `SELECT DISTINCT ON (on) ...` query, which keeps the first
        /// row of each set of rows that agree on `on` (pair it with an
        /// `ORDER BY` that starts with the same expressions).
        pub fn select_distinct_on<'db, 'q, On, Columns>(
            &'db self,
            on: On,
            columns: Columns,
        ) -> $crate::builder::postgres::common::DrizzleBuilder<
            'db,
            $runner,
            Schema,
            drizzle_postgres::builder::QueryBuilder<
                'q,
                Schema,
                drizzle_core::builder::SelectInitial,
                (),
                Columns::Marker,
                (),
                drizzle_core::row::DistinctOnRows<On::Sources>,
            >,
            drizzle_core::builder::SelectInitial,
        >
        where
            On: drizzle_core::ToSQL<'q, PostgresValue<'q>> + drizzle_core::expr::ExprSources,
            Columns: drizzle_core::ToSQL<'q, PostgresValue<'q>> + drizzle_core::IntoSelectTarget,
        {
            $crate::builder::postgres::common::DrizzleBuilder::new(
                self,
                drizzle_postgres::builder::QueryBuilder::new::<Schema>()
                    .select_distinct_on(on, columns),
            )
        }
    };
}
pub(crate) use postgres_start_methods;

/// Defines the `setting` method of a driver's handle or transaction. The
/// bounds are the marker traits a statement needs to run there.
macro_rules! postgres_setting_method {
    (@define $(#[$doc:meta])* [$($async:tt)?] [$($await:tt)*] $($bound:ident),+) => {
        $(#[$doc])*
        pub $($async)? fn setting<S>(
            &self,
            statement: S,
        ) -> drizzle_core::error::Result<S::Output>
        where
            S: $(drizzle_postgres::setting::$bound +)+,
        {
            let value: Option<Option<String>> = self.get(statement.statement())$($await)*?;
            statement.decode(value.flatten().as_deref())
        }
    };
    (handle [$($async:tt)?] [$($await:tt)*]) => {
        $crate::builder::postgres::common::postgres_setting_method! { @define
            /// Runs a [`setting`](crate::postgres::setting) statement on this
            /// connection and returns the value now in effect.
            ///
            /// `.set(value)` lasts as long as the connection. Behind a
            /// transaction-mode pooler the next statement may run on another
            /// one; there, use `.set_local(value)` in a transaction.
            ///
            /// # Examples
            ///
            /// ```no_run
            /// # #[cfg(feature = "postgres-sync")]
            /// # fn main() -> drizzle::Result<()> {
            /// use drizzle::postgres::setting::{self, SearchPath};
            /// use drizzle::postgres::sync::Drizzle;
            /// use std::time::Duration;
            ///
            /// let client = ::postgres::Client::connect("host=localhost", ::postgres::NoTls)?;
            /// let (db, ()) = Drizzle::new(client);
            ///
            /// db.setting(setting::STATEMENT_TIMEOUT.set(Duration::from_secs(30)))?;
            /// let path: SearchPath = db.setting(setting::SEARCH_PATH.get())?;
            /// # Ok(())
            /// # }
            /// # #[cfg(not(feature = "postgres-sync"))]
            /// # fn main() {}
            /// ```
            ///
            /// # Errors
            ///
            /// Returns an error when PostgreSQL rejects the value, or when the
            /// role may not change the setting.
            [$($async)?] [$($await)*] SessionStatement
        }
    };
    (transaction [$($async:tt)?] [$($await:tt)*]) => {
        $crate::builder::postgres::common::postgres_setting_method! { @define
            /// Runs a [`setting`](crate::postgres::setting) statement inside
            /// the transaction and returns the value now in effect.
            ///
            /// `.set_local(value)` ends with the transaction. `.set(value)`
            /// stays in effect on the connection once the transaction commits.
            ///
            /// # Errors
            ///
            /// Returns an error when PostgreSQL rejects the value, or when the
            /// role may not change the setting. The transaction can then only
            /// be rolled back.
            [$($async)?] [$($await)*] SettingStatement
        }
    };
}
pub(crate) use postgres_setting_method;
