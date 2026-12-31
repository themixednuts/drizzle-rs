use drizzle_core::SQLColumn;

use crate::values::PostgresValue;
/// A column of a `PostgreSQL` table, with its auto-increment settings.
///
/// Implemented by `#[PostgresTable]` for every column type it generates.
pub trait PostgresColumn<'a>: SQLColumn<'a, PostgresValue<'a>> {
    /// `true` for a `serial` column.
    const SERIAL: bool = false;
    /// `true` for a `bigserial` column.
    const BIGSERIAL: bool = false;
    /// `true` for a `GENERATED ... AS IDENTITY` column.
    const GENERATED_IDENTITY: bool = false;
    /// Whether an identity column is `GENERATED ALWAYS` rather than `GENERATED
    /// BY DEFAULT`. Has no meaning unless `GENERATED_IDENTITY` is `true`.
    const IDENTITY_ALWAYS: bool = true;
}

impl<'a, T> PostgresColumn<'a> for &T
where
    T: PostgresColumn<'a>,
    for<'r> &'r T: SQLColumn<'a, PostgresValue<'a>>,
{
    const SERIAL: bool = T::SERIAL;
    const BIGSERIAL: bool = T::BIGSERIAL;
    const GENERATED_IDENTITY: bool = T::GENERATED_IDENTITY;
    const IDENTITY_ALWAYS: bool = T::IDENTITY_ALWAYS;
}
