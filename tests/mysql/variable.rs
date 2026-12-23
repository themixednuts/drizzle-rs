//! `db.variable(..)` and `tx.variable(..)` against each driver.

use std::time::Duration;

use crate::common::schema::mysql::*;
use drizzle::mysql::prelude::*;
use drizzle::mysql::variable::{self, SQLMode, SQLModes};

#[drizzle::test]
fn variables_read_back_their_own_type(db: &mut TestDb<TestSchema>) {
    for variable in [
        variable::FOREIGN_KEY_CHECKS,
        variable::UNIQUE_CHECKS,
        variable::SQL_SAFE_UPDATES,
        variable::TRANSACTION_READ_ONLY,
    ] {
        for value in [true, false] {
            let now = result!(db.variable(variable.set(value))).unwrap();
            assert_eq!(now, value, "{variable:?}");
            let now = result!(db.variable(variable.get())).unwrap();
            assert_eq!(now, value, "{variable:?}");
        }
        result!(db.variable(variable.reset())).unwrap();
    }
    for variable in [
        variable::CTE_MAX_RECURSION_DEPTH,
        variable::GROUP_CONCAT_MAX_LEN,
        variable::JOIN_BUFFER_SIZE,
        variable::MAX_JOIN_SIZE,
        variable::SORT_BUFFER_SIZE,
        variable::TMP_TABLE_SIZE,
    ] {
        let now = result!(db.variable(variable.set(1 << 20))).unwrap();
        assert_eq!(now, 1 << 20, "{variable:?}");
        result!(db.variable(variable.reset())).unwrap();
    }
    for variable in [
        variable::MAX_EXECUTION_TIME,
        variable::INNODB_LOCK_WAIT_TIMEOUT,
        variable::LOCK_WAIT_TIMEOUT,
        variable::NET_READ_TIMEOUT,
        variable::NET_WRITE_TIMEOUT,
        variable::WAIT_TIMEOUT,
    ] {
        let minute = Duration::from_secs(60);
        let now = result!(db.variable(variable.set(minute))).unwrap();
        assert_eq!(now, minute, "{variable:?}");
        result!(db.variable(variable.reset())).unwrap();
    }
    for level in [
        IsolationLevel::ReadUncommitted,
        IsolationLevel::ReadCommitted,
        IsolationLevel::Serializable,
        IsolationLevel::RepeatableRead,
    ] {
        let now = result!(db.variable(variable::TRANSACTION_ISOLATION.set(level))).unwrap();
        assert_eq!(now, level);
    }
}

#[drizzle::test]
fn out_of_range_values_report_what_the_server_chose(db: &mut TestDb<TestSchema>) {
    let length = result!(db.variable(variable::GROUP_CONCAT_MAX_LEN.set(1))).unwrap();
    assert!(length > 1, "{length}");
    let timeout = result!(db.variable(variable::WAIT_TIMEOUT.set(Duration::MAX))).unwrap();
    assert!(timeout > Duration::from_secs(60) && timeout < Duration::MAX);
}

#[drizzle::test]
fn sql_modes_change_one_flag_at_a_time(db: &mut TestDb<TestSchema>) {
    let modes = result!(db.variable(variable::SQL_MODE.get())).unwrap();
    assert!(modes.contains(SQLMode::OnlyFullGroupBy) && modes.contains(SQLMode::StrictTransTables));

    let relaxed = modes.clone().without(SQLMode::OnlyFullGroupBy);
    let now = result!(db.variable(variable::SQL_MODE.set(relaxed.clone()))).unwrap();
    assert_eq!(now, relaxed);

    for mode in [
        SQLMode::AllowInvalidDates,
        SQLMode::ErrorForDivisionByZero,
        SQLMode::NoAutoValueOnZero,
        SQLMode::NoEngineSubstitution,
        SQLMode::NoZeroDate,
        SQLMode::NoZeroInDate,
        SQLMode::OnlyFullGroupBy,
        SQLMode::PadCharToFullLength,
        SQLMode::StrictAllTables,
        SQLMode::StrictTransTables,
        SQLMode::TimeTruncateFractional,
    ] {
        let only = SQLModes::new().with(mode);
        let now = result!(db.variable(variable::SQL_MODE.set(only.clone()))).unwrap();
        assert_eq!(now, only);
    }
    let none = result!(db.variable(variable::SQL_MODE.set(SQLModes::new()))).unwrap();
    assert_eq!(none, SQLModes::new());

    assert_eq!(
        result!(db.variable(variable::SQL_MODE.reset())).unwrap(),
        modes
    );
}

/// `SET SESSION foreign_key_checks = DEFAULT` would turn the checks off.
#[drizzle::test]
fn a_reset_turns_the_checks_back_on(db: &mut TestDb<TestSchema>) {
    for variable in [variable::FOREIGN_KEY_CHECKS, variable::UNIQUE_CHECKS] {
        assert!(!result!(db.variable(variable.set(false))).unwrap());
        assert!(result!(db.variable(variable.reset())).unwrap());
    }
}

#[drizzle::test]
fn variables_change_inside_a_transaction(db: &mut TestDb<TestSchema>) {
    result!(db.transaction(TransactionConfig::default(), |tx| {
        assert!(!result!(
            tx.variable(variable::FOREIGN_KEY_CHECKS.set(false))
        )?);
        assert!(!result!(tx.variable(variable::FOREIGN_KEY_CHECKS.get()))?);
        assert!(result!(tx.variable(variable::FOREIGN_KEY_CHECKS.reset()))?);
        Ok(())
    }))
    .unwrap();
}

/// What the module documents about handles over a pool.
#[cfg(feature = "mysql-async")]
#[tokio::test]
async fn a_pool_resets_the_variables_of_a_returned_connection() -> drizzle::Result<()> {
    use crate::common::helpers::mysql_async_setup;
    use mysql_async::{OptsBuilder, Pool, PoolConstraints, PoolOpts};

    let one = PoolConstraints::new(1, 1).expect("one connection is a valid pool");
    let options = OptsBuilder::from_opts(mysql_async_setup::options())
        .pool_opts(PoolOpts::default().with_constraints(one));
    let (db, ()) = drizzle::mysql::mysql_async::Drizzle::<_, ()>::new(Pool::new(options));
    for _ in 0..2 {
        db.transaction(TransactionConfig::default(), async |tx| {
            assert!(tx.variable(variable::FOREIGN_KEY_CHECKS.get()).await?);
            assert!(!tx.variable(variable::FOREIGN_KEY_CHECKS.set(false)).await?);
            Ok(())
        })
        .await?;
    }
    db.disconnect()
        .await
        .map_err(|error| drizzle::error::DrizzleError::driver("MySQL", error))
}
