//! `MySQL` transaction options: isolation level, access mode and consistent
//! snapshot. The `drizzle` crate's `MySQL` drivers take a
//! [`TransactionConfig`] when starting a transaction.

use core::marker::PhantomData;

/// MySQL transaction isolation level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolationLevel {
    /// `READ UNCOMMITTED`.
    ReadUncommitted,
    /// `READ COMMITTED`.
    ReadCommitted,
    /// `REPEATABLE READ` (the InnoDB default).
    RepeatableRead,
    /// `SERIALIZABLE`.
    Serializable,
}

impl core::fmt::Display for IsolationLevel {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::ReadUncommitted => "READ UNCOMMITTED",
            Self::ReadCommitted => "READ COMMITTED",
            Self::RepeatableRead => "REPEATABLE READ",
            Self::Serializable => "SERIALIZABLE",
        })
    }
}

/// MySQL transaction access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    /// Reject writes in the transaction.
    ReadOnly,
    /// Permit reads and writes.
    ReadWrite,
}

impl core::fmt::Display for AccessMode {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::ReadOnly => "READ ONLY",
            Self::ReadWrite => "READ WRITE",
        })
    }
}

/// Options for starting a `MySQL` transaction: isolation level, access mode and
/// consistent snapshot.
///
/// The default leaves every choice to the server. Use [`Self::builder`] when the
/// choices are known in code; it only offers [`snapshot`](ConfigBuilder::snapshot)
/// after [`repeatable_read`](ConfigBuilder::repeatable_read), the only level where
/// `MySQL` takes one. Use the setters on this type for choices made at runtime.
///
/// # Examples
///
/// ```
/// use drizzle_mysql::{AccessMode, IsolationLevel, TransactionConfig};
///
/// let config = TransactionConfig::builder()
///     .repeatable_read()
///     .read_only()
///     .snapshot()
///     .build();
///
/// assert_eq!(config.isolation(), Some(IsolationLevel::RepeatableRead));
/// assert_eq!(config.access(), Some(AccessMode::ReadOnly));
/// assert!(config.consistent_snapshot());
/// ```
///
/// ```compile_fail
/// use drizzle_mysql::TransactionConfig;
///
/// // MySQL cannot provide this snapshot under SERIALIZABLE isolation.
/// let _ = TransactionConfig::builder()
///     .serializable()
///     .snapshot();
/// ```
///
/// The options apply to the outer transaction. A nested one is a savepoint and
/// takes none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransactionConfig {
    isolation_level: Option<IsolationLevel>,
    access_mode: Option<AccessMode>,
    consistent_snapshot: bool,
}

impl TransactionConfig {
    /// Uses server defaults for every option.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            isolation_level: None,
            access_mode: None,
            consistent_snapshot: false,
        }
    }

    /// Starts a [`ConfigBuilder`], which checks option combinations at compile time.
    pub const fn builder() -> ConfigBuilder {
        ConfigBuilder::new()
    }

    /// Sets the isolation level.
    ///
    /// Any level other than `REPEATABLE READ` clears a requested consistent
    /// snapshot.
    #[must_use]
    pub const fn isolation_level(mut self, level: IsolationLevel) -> Self {
        self.isolation_level = Some(level);
        if !matches!(level, IsolationLevel::RepeatableRead) {
            self.consistent_snapshot = false;
        }
        self
    }

    /// Sets the access mode.
    #[must_use]
    pub const fn access_mode(mut self, mode: AccessMode) -> Self {
        self.access_mode = Some(mode);
        self
    }

    /// Requests `WITH CONSISTENT SNAPSHOT`, and sets `REPEATABLE READ`, the only
    /// isolation level where `MySQL` takes it.
    #[must_use]
    pub const fn with_consistent_snapshot(mut self) -> Self {
        self.isolation_level = Some(IsolationLevel::RepeatableRead);
        self.consistent_snapshot = true;
        self
    }

    /// Returns the isolation level, or `None` for the server default.
    #[must_use]
    pub const fn isolation(&self) -> Option<IsolationLevel> {
        self.isolation_level
    }

    /// Returns the access mode, or `None` for the server default.
    #[must_use]
    pub const fn access(&self) -> Option<AccessMode> {
        self.access_mode
    }

    /// Returns whether a consistent snapshot was requested.
    #[must_use]
    pub const fn consistent_snapshot(&self) -> bool {
        self.consistent_snapshot
    }
}

/// Builds a [`TransactionConfig`], rejecting meaningless combinations at compile
/// time. The type parameter tracks the isolation level and is inferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ConfigBuilder<Isolation = state::ServerDefault> {
    config: TransactionConfig,
    state: PhantomData<Isolation>,
}

impl ConfigBuilder {
    const fn new() -> Self {
        Self {
            config: TransactionConfig::new(),
            state: PhantomData,
        }
    }
}

impl<Isolation> ConfigBuilder<Isolation> {
    const fn isolation<Next>(mut self, level: IsolationLevel) -> ConfigBuilder<Next> {
        self.config.isolation_level = Some(level);
        if !matches!(level, IsolationLevel::RepeatableRead) {
            self.config.consistent_snapshot = false;
        }
        ConfigBuilder {
            config: self.config,
            state: PhantomData,
        }
    }

    /// Selects an isolation level supplied at runtime.
    ///
    /// Because the level is not known at compile time,
    /// [`snapshot`](ConfigBuilder::snapshot) is not available afterwards; use
    /// [`TransactionConfig::with_consistent_snapshot`] instead.
    pub const fn isolation_level(self, level: IsolationLevel) -> ConfigBuilder<state::Dynamic> {
        self.isolation(level)
    }

    /// Uses `READ UNCOMMITTED` isolation.
    pub const fn read_uncommitted(self) -> ConfigBuilder<state::ReadUncommitted> {
        self.isolation(IsolationLevel::ReadUncommitted)
    }

    /// Uses `READ COMMITTED` isolation.
    pub const fn read_committed(self) -> ConfigBuilder<state::ReadCommitted> {
        self.isolation(IsolationLevel::ReadCommitted)
    }

    /// Uses `REPEATABLE READ` isolation.
    pub const fn repeatable_read(self) -> ConfigBuilder<state::RepeatableRead> {
        self.isolation(IsolationLevel::RepeatableRead)
    }

    /// Uses `SERIALIZABLE` isolation.
    pub const fn serializable(self) -> ConfigBuilder<state::Serializable> {
        self.isolation(IsolationLevel::Serializable)
    }

    /// Rejects writes in the transaction.
    pub const fn read_only(mut self) -> Self {
        self.config.access_mode = Some(AccessMode::ReadOnly);
        self
    }

    /// Permits reads and writes in the transaction.
    pub const fn read_write(mut self) -> Self {
        self.config.access_mode = Some(AccessMode::ReadWrite);
        self
    }

    /// Returns the finished [`TransactionConfig`].
    #[must_use]
    pub const fn build(self) -> TransactionConfig {
        self.config
    }
}

impl ConfigBuilder<state::RepeatableRead> {
    /// Requests `START TRANSACTION WITH CONSISTENT SNAPSHOT`.
    ///
    /// Only available after [`repeatable_read`](ConfigBuilder::repeatable_read).
    /// Selecting another isolation level afterwards clears it.
    pub const fn snapshot(mut self) -> Self {
        self.config.consistent_snapshot = true;
        self
    }
}

/// Typestate markers used by [`ConfigBuilder`].
#[doc(hidden)]
pub mod state {
    /// Server-selected isolation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ServerDefault;
    /// Isolation supplied at runtime.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Dynamic;
    /// `READ UNCOMMITTED` isolation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ReadUncommitted;
    /// `READ COMMITTED` isolation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ReadCommitted;
    /// `REPEATABLE READ` isolation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RepeatableRead;
    /// `SERIALIZABLE` isolation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Serializable;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transaction_options_default_to_server_policy() {
        assert_eq!(TransactionConfig::new(), TransactionConfig::default());
    }

    #[test]
    fn builder_preserves_selected_options() {
        let config = TransactionConfig::builder()
            .repeatable_read()
            .read_only()
            .snapshot()
            .build();

        assert_eq!(config.isolation(), Some(IsolationLevel::RepeatableRead));
        assert_eq!(config.access(), Some(AccessMode::ReadOnly));
        assert!(config.consistent_snapshot());
    }

    #[test]
    fn runtime_options_remain_available() {
        let config = TransactionConfig::new()
            .isolation_level(IsolationLevel::Serializable)
            .access_mode(AccessMode::ReadWrite)
            .with_consistent_snapshot();

        assert_eq!(config.isolation(), Some(IsolationLevel::RepeatableRead));
        assert_eq!(config.access(), Some(AccessMode::ReadWrite));
        assert!(config.consistent_snapshot());
    }

    #[test]
    fn runtime_isolation_change_clears_snapshot() {
        let config = TransactionConfig::new()
            .with_consistent_snapshot()
            .isolation_level(IsolationLevel::Serializable);

        assert_eq!(config.isolation(), Some(IsolationLevel::Serializable));
        assert!(!config.consistent_snapshot());
    }

    #[test]
    fn repeated_runtime_isolation_preserves_snapshot() {
        let config = TransactionConfig::new()
            .with_consistent_snapshot()
            .isolation_level(IsolationLevel::RepeatableRead);

        assert!(config.consistent_snapshot());
    }

    #[test]
    fn changing_isolation_clears_snapshot() {
        let config = TransactionConfig::builder()
            .repeatable_read()
            .snapshot()
            .serializable()
            .build();

        assert_eq!(config.isolation(), Some(IsolationLevel::Serializable));
        assert!(!config.consistent_snapshot());
    }

    #[test]
    fn repeated_builder_isolation_preserves_snapshot() {
        let config = TransactionConfig::builder()
            .repeatable_read()
            .snapshot()
            .repeatable_read()
            .build();

        assert!(config.consistent_snapshot());
    }
}
