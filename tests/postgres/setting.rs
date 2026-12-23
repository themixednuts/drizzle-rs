//! `db.setting(..)` and `tx.setting(..)` against each driver.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use std::time::Duration;

use crate::common::schema::postgres::*;
use drizzle::postgres::prelude::*;
use drizzle::postgres::setting::{
    self, ByteSize, Custom, MessageLevel, PlanCacheMode, ReplicationRole, SearchPath, Setting,
    SynchronousCommit,
};

const TENANT: Setting<i64, Custom> = setting::custom("drizzle_test.tenant");

#[drizzle::test]
fn settings_read_back_their_own_type(db: &mut TestDb<SimpleSchema>) {
    // PostgreSQL reports these in the largest unit that fits exactly.
    for (asked, stored) in [
        (Duration::from_millis(1500), Duration::from_millis(1500)),
        (Duration::from_secs(90), Duration::from_secs(90)),
        (Duration::from_secs(120), Duration::from_secs(120)),
        (Duration::from_secs(7200), Duration::from_secs(7200)),
        (Duration::from_secs(172_800), Duration::from_secs(172_800)),
        (Duration::from_nanos(1), Duration::from_millis(1)),
        (Duration::ZERO, Duration::ZERO),
    ] {
        assert_eq!(
            result!(db.setting(setting::LOCK_TIMEOUT.set(asked))).unwrap(),
            stored
        );
    }
    for size in [
        ByteSize::kib(1025),
        ByteSize::mib(64),
        ByteSize::gib(1),
        ByteSize::bytes(65536),
    ] {
        assert_eq!(
            result!(db.setting(setting::WORK_MEM.set(size))).unwrap(),
            size
        );
    }
    for path in [
        SearchPath::new(["$user", "public"]),
        SearchPath::new(["My \"App\", v2", "public"]),
        SearchPath::default(),
    ] {
        assert_eq!(
            result!(db.setting(setting::SEARCH_PATH.set(path.clone()))).unwrap(),
            path
        );
    }
    result!(db.setting(setting::SEARCH_PATH.reset())).unwrap();

    assert!(!result!(db.setting(setting::JIT.set(false))).unwrap());
    assert_eq!(
        result!(db.setting(setting::RANDOM_PAGE_COST.set(1.25))).unwrap(),
        1.25
    );
    assert_eq!(
        result!(db.setting(setting::MAX_PARALLEL_WORKERS_PER_GATHER.set(3))).unwrap(),
        3
    );
    assert_eq!(
        result!(db.setting(setting::TIME_ZONE.set("Europe/Paris".into()))).unwrap(),
        "Europe/Paris"
    );
    result!(db.setting(setting::TIME_ZONE.reset())).unwrap();
}

#[drizzle::test]
fn enumerated_settings_accept_every_value(db: &mut TestDb<SimpleSchema>) {
    for value in [
        SynchronousCommit::Off,
        SynchronousCommit::Local,
        SynchronousCommit::RemoteWrite,
        SynchronousCommit::On,
        SynchronousCommit::RemoteApply,
    ] {
        let now = result!(db.setting(setting::SYNCHRONOUS_COMMIT.set(value))).unwrap();
        assert_eq!(now, value);
    }
    for value in [
        MessageLevel::Debug5,
        MessageLevel::Debug4,
        MessageLevel::Debug3,
        MessageLevel::Debug2,
        MessageLevel::Debug1,
        MessageLevel::Log,
        MessageLevel::Notice,
        MessageLevel::Warning,
        MessageLevel::Error,
    ] {
        let now = result!(db.setting(setting::CLIENT_MIN_MESSAGES.set(value))).unwrap();
        assert_eq!(now, value);
    }
    for value in [
        ReplicationRole::Replica,
        ReplicationRole::Local,
        ReplicationRole::Origin,
    ] {
        let now = result!(db.setting(setting::SESSION_REPLICATION_ROLE.set(value))).unwrap();
        assert_eq!(now, value);
    }
    for value in [
        PlanCacheMode::ForceGenericPlan,
        PlanCacheMode::ForceCustomPlan,
        PlanCacheMode::Auto,
    ] {
        let now = result!(db.setting(setting::PLAN_CACHE_MODE.set(value))).unwrap();
        assert_eq!(now, value);
    }
    for value in [
        IsolationLevel::ReadUncommitted,
        IsolationLevel::RepeatableRead,
        IsolationLevel::Serializable,
        IsolationLevel::ReadCommitted,
    ] {
        let now = result!(db.setting(setting::DEFAULT_TRANSACTION_ISOLATION.set(value))).unwrap();
        assert_eq!(now, value);
    }
}

/// Reads every other constant, so a wrong name or type fails here.
#[drizzle::test]
fn remaining_settings_decode(db: &mut TestDb<SimpleSchema>) {
    result!(db.setting(setting::APPLICATION_NAME.get())).unwrap();
    result!(db.setting(setting::DEFAULT_TRANSACTION_DEFERRABLE.get())).unwrap();
    result!(db.setting(setting::DEFAULT_TRANSACTION_READ_ONLY.get())).unwrap();
    assert!(result!(db.setting(setting::EFFECTIVE_CACHE_SIZE.get())).unwrap() > ByteSize::mib(1));
    result!(db.setting(setting::ENABLE_SEQSCAN.get())).unwrap();
    result!(db.setting(setting::IDLE_IN_TRANSACTION_SESSION_TIMEOUT.get())).unwrap();
    result!(db.setting(setting::IDLE_SESSION_TIMEOUT.get())).unwrap();
    result!(db.setting(setting::MAINTENANCE_WORK_MEM.get())).unwrap();
    assert_eq!(result!(db.setting(setting::ROLE.get())).unwrap(), "none");
    assert!(result!(db.setting(setting::ROW_SECURITY.get())).unwrap());
    result!(db.setting(setting::STATEMENT_TIMEOUT.get())).unwrap();
    result!(db.setting(setting::TEMP_BUFFERS.get())).unwrap();
    result!(db.setting(setting::TRANSACTION_TIMEOUT.get())).unwrap();
}

#[drizzle::test]
fn a_reset_returns_the_default(db: &mut TestDb<SimpleSchema>) {
    let default = result!(db.setting(setting::STATEMENT_TIMEOUT.get())).unwrap();
    result!(db.setting(setting::STATEMENT_TIMEOUT.set(Duration::from_secs(77)))).unwrap();
    assert_eq!(
        result!(db.setting(setting::STATEMENT_TIMEOUT.reset())).unwrap(),
        default
    );
}

#[drizzle::test]
fn a_local_setting_ends_with_its_transaction(db: &mut TestDb<SimpleSchema>) {
    let before = result!(db.setting(setting::LOCK_TIMEOUT.get())).unwrap();
    result!(db.transaction(TransactionConfig::new(), |tx| {
        let second = Duration::from_secs(1);
        assert_eq!(
            result!(tx.setting(setting::LOCK_TIMEOUT.set_local(second)))?,
            second
        );
        assert_eq!(result!(tx.setting(setting::LOCK_TIMEOUT.get()))?, second);
        Ok(())
    }))
    .unwrap();
    assert_eq!(
        result!(db.setting(setting::LOCK_TIMEOUT.get())).unwrap(),
        before
    );
}

#[drizzle::test]
fn custom_settings_are_optional(db: &mut TestDb<SimpleSchema>) {
    assert_eq!(result!(db.setting(TENANT.get())).unwrap(), None);
    result!(db.transaction(TransactionConfig::new(), |tx| {
        assert_eq!(result!(tx.setting(TENANT.set_local(42)))?, Some(42));
        assert_eq!(result!(tx.setting(TENANT.get()))?, Some(42));
        Ok(())
    }))
    .unwrap();
    // PostgreSQL now reports an empty string instead of a missing setting.
    assert_eq!(result!(db.setting(TENANT.get())).unwrap(), None);
    assert_eq!(result!(db.setting(TENANT.set(7))).unwrap(), Some(7));
    assert_eq!(result!(db.setting(TENANT.reset())).unwrap(), None);
}

/// The use the custom settings are for: a policy that reads the tenant.
#[drizzle::test]
fn row_security_policies_see_a_local_setting(db: &mut TestDb<SimpleSchema>) {
    let unique = std::process::id();
    let role = format!("drizzle_setting_{unique}_{}", line!());
    let table = format!("setting_rls_{unique}");
    result!(db.transaction(TransactionConfig::new(), |tx| {
        for sql in [
            format!("CREATE ROLE {role}"),
            format!("CREATE TEMP TABLE {table} (tenant bigint)"),
            format!("INSERT INTO {table} VALUES (1), (2), (2)"),
            format!("GRANT SELECT ON {table} TO {role}"),
            format!("ALTER TABLE {table} ENABLE ROW LEVEL SECURITY"),
            format!(
                "CREATE POLICY tenant ON {table} USING (tenant = \
                 nullif(current_setting('drizzle_test.tenant', true), '')::bigint)"
            ),
        ] {
            result!(tx.execute(SQL::raw(sql)))?;
        }
        assert_eq!(
            result!(tx.setting(setting::ROLE.set_local(role.clone())))?,
            role
        );
        for (tenant, visible) in [(1, 1), (2, 2), (3, 0)] {
            result!(tx.setting(TENANT.set_local(tenant)))?;
            let count: RowCount =
                result!(tx.get(SQL::raw(format!("SELECT count(*) AS count FROM {table}"))))?
                    .expect("a row");
            assert_eq!(count.count, visible, "tenant {tenant}");
        }
        // Undo the role and table.
        Err::<(), _>(drizzle::error::DrizzleError::Other("undo".into()))
    }))
    .unwrap_err();
}

#[derive(PostgresFromRow)]
struct RowCount {
    count: i64,
}

#[drizzle::test]
fn values_cannot_inject_sql(db: &mut TestDb<SimpleSchema>) {
    let name = "x', false); SELECT pg_sleep(9); --";
    assert_eq!(
        result!(db.setting(setting::APPLICATION_NAME.set(name.into()))).unwrap(),
        name
    );
    assert!(result!(db.setting(setting::TIME_ZONE.set("Nowhere/Else".into()))).is_err());
}
