//! The result of a `MySQL` statement that changes rows.

/// What a `MySQL` `INSERT`, `UPDATE` or `DELETE` did, the same for every driver.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MySQLMutationResult {
    affected_rows: u64,
    last_insert_id: Option<u64>,
}

impl MySQLMutationResult {
    /// Creates a result from what the server reported.
    #[must_use]
    pub const fn new(affected_rows: u64, last_insert_id: Option<u64>) -> Self {
        Self {
            affected_rows,
            last_insert_id,
        }
    }

    /// Returns the number of rows changed, as the server counts them.
    #[must_use]
    pub const fn affected_rows(self) -> u64 {
        self.affected_rows
    }

    /// Returns the first `AUTO_INCREMENT` value the statement generated, if any.
    ///
    /// The other rows of the statement do not always have the values that
    /// follow it.
    #[must_use]
    pub const fn last_insert_id(self) -> Option<u64> {
        self.last_insert_id
    }
}
