#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use drizzle::error::DrizzleError;
use drizzle::postgres::prelude::*;
use drizzle::postgres::traits::DrizzlePostgresColumn;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct U32Be(u32);

impl U32Be {
    fn from_bytes(value: &[u8]) -> Result<Self, DrizzleError> {
        let bytes: [u8; 4] = value.try_into().map_err(|_| {
            DrizzleError::ConversionError(
                format!("expected 4 bytes for U32Be, got {}", value.len()).into(),
            )
        })?;
        Ok(Self(u32::from_be_bytes(bytes)))
    }
}

impl DrizzlePostgresColumn for U32Be {
    type SQLType = drizzle::postgres::types::Bytea;

    const SQL_TYPE: &'static str = "BYTEA";

    fn decode(row: &drizzle::postgres::Row, idx: usize) -> Result<Self, DrizzleError> {
        let bytes: Vec<u8> = row.get::<_, Vec<u8>>(idx);
        Self::from_bytes(&bytes)
    }

    #[cfg(feature = "query")]
    fn decode_json(value: &drizzle::core::serde_json::Value) -> Result<Self, DrizzleError> {
        Self::from_bytes(&drizzle::core::query::decode_postgres_bytea(value.clone())?)
    }

    fn encode(&self) -> PostgresValue<'_> {
        PostgresValue::Bytea(Cow::Owned(self.0.to_be_bytes().to_vec()))
    }

    fn encode_owned(self) -> PostgresValue<'static> {
        PostgresValue::from(self.0.to_be_bytes().to_vec())
    }
}

impl drizzle::core::FromDrizzleRow<drizzle::postgres::Row> for U32Be {
    const COLUMN_COUNT: usize = 1;

    fn from_row_at(row: &drizzle::postgres::Row, offset: usize) -> Result<Self, DrizzleError> {
        Self::decode(row, offset)
    }
}

impl drizzle::core::RowColumnList<drizzle::postgres::Row> for U32Be {
    type Columns = drizzle::core::Cons<Self, drizzle::core::Nil>;
}

impl drizzle::core::NullProbeRow<drizzle::postgres::Row> for U32Be {
    fn is_null_at(row: &drizzle::postgres::Row, offset: usize) -> Result<bool, DrizzleError> {
        use drizzle::core::FromDrizzleRow;
        Ok(Option::<Vec<u8>>::from_row_at(row, offset)?.is_none())
    }
}

#[cfg(feature = "aws-data-api")]
impl drizzle::core::FromDrizzleRow<drizzle::postgres::aws_data_api::Row> for U32Be {
    const COLUMN_COUNT: usize = 1;

    fn from_row_at(
        row: &drizzle::postgres::aws_data_api::Row,
        offset: usize,
    ) -> Result<Self, DrizzleError> {
        let bytes = <Vec<u8> as drizzle::core::FromDrizzleRow<
            drizzle::postgres::aws_data_api::Row,
        >>::from_row_at(row, offset)?;
        Self::from_bytes(&bytes)
    }
}

// `Option<U32Be>` columns decode through the `Option<T: NullProbeRow>` impl.
#[cfg(feature = "aws-data-api")]
impl drizzle::core::NullProbeRow<drizzle::postgres::aws_data_api::Row> for U32Be {
    fn is_null_at(
        row: &drizzle::postgres::aws_data_api::Row,
        offset: usize,
    ) -> Result<bool, DrizzleError> {
        drizzle::postgres::aws_data_api::is_null_at(row, offset)
    }
}

#[test]
fn custom_postgres_column_from_bytes_rejects_invalid_length() {
    assert!(U32Be::from_bytes(&[1, 2, 3]).is_err());
}

#[test]
fn custom_postgres_column_encode_uses_bytea() {
    let PostgresValue::Bytea(bytes) = U32Be(0x0a0b_0c0d).encode() else {
        panic!("U32Be should encode as BYTEA");
    };

    assert_eq!(bytes.as_ref(), &[0x0a, 0x0b, 0x0c, 0x0d]);
}

crate::common::custom_columns::shared_custom_column_suite!(
    postgres,
    PostgresTable,
    PostgresSchema,
    PostgresFromRow,
    "BYTEA"
);
