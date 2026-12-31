//! Leaf `FromDrizzleRow` impls for PostgreSQL driver rows
//! (`tokio_postgres::Row`, `postgres::Row`).
//!
//! Both rows decode cells through `postgres_types::FromSql`. A blanket impl
//! keyed on [`PostgresValueRow`] (as SQLite does with
//! [`SQLiteValueRow`](super::sqlite_value::SQLiteValueRow)) would overlap
//! under coherence rules, so instead:
//!
//! * [`PostgresValueRow`] adapts each row type's `try_get` and maps its
//!   error;
//! * `impl_postgres_value_row!(Row)` emits every leaf impl and the
//!   `Option<T: NullProbeRow<R>>` impl for one concrete row type;
//! * the macro is invoked once per enabled driver.
//!
//! A new PostgreSQL driver needs a `PostgresValueRow` impl and one macro
//! call.

use crate::error::DrizzleError;
use crate::prelude::ToString;
use crate::row::{FromDrizzleRow, NullProbeRow};

mod text;

// Re-export the `FromSql` trait from whichever postgres crate is enabled.
// Both `tokio_postgres::types::FromSql` and `postgres::types::FromSql`
// resolve to the same `postgres_types::FromSql<'a>` trait at link time, so
// only one needs to be in scope.
#[cfg(all(feature = "postgres-sync", not(feature = "tokio-postgres")))]
pub use ::postgres::types::FromSql;
#[cfg(all(feature = "postgres-sync", not(feature = "tokio-postgres")))]
use ::postgres::types::{Kind, Type};
#[cfg(feature = "tokio-postgres")]
pub use ::tokio_postgres::types::FromSql;
#[cfg(feature = "tokio-postgres")]
use ::tokio_postgres::types::{Kind, Type};

#[cfg(all(
    feature = "serde",
    feature = "postgres-sync",
    not(feature = "tokio-postgres")
))]
use ::postgres::types::Json as DriverJson;
#[cfg(all(feature = "serde", feature = "tokio-postgres"))]
use ::tokio_postgres::types::Json as DriverJson;

/// Decodes any column type without reading its bytes, so
/// `Option<AnyNullProbe>` is `None` exactly when the cell is NULL.
///
/// Macro-generated NULL checks use it instead of guessing a concrete type:
/// a guess that does not match the column's wire type fails
/// `FromSql::accepts` instead of reporting NULL.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct AnyNullProbe;

impl<'a> FromSql<'a> for AnyNullProbe {
    fn from_sql(_: &Type, _: &'a [u8]) -> Result<Self, Box<dyn core::error::Error + Sync + Send>> {
        Ok(Self)
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// Implemented by Postgres-flavored row types whose cells are decoded through
/// `postgres_types::FromSql`. Drivers supply a one-method adapter that
/// forwards to their native `try_get`; `impl_postgres_value_row!` then emits
/// every leaf [`FromDrizzleRow`] impl for that row type.
pub trait PostgresValueRow {
    /// Reads the column at `offset` through `FromSql`, mapping the driver's
    /// error to [`DrizzleError`].
    fn try_get_from_sql<'a, T>(&'a self, offset: usize) -> Result<T, DrizzleError>
    where
        T: FromSql<'a>;
}

/// The raw bytes of a BYTEA, MACADDR or MACADDR8 cell. Their binary wire
/// formats are the bytes themselves, so a `[u8; N]` reads whichever the
/// column is declared as.
struct RawBytes<'a>(&'a [u8]);

impl<'a> FromSql<'a> for RawBytes<'a> {
    fn from_sql(
        _: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn core::error::Error + Sync + Send>> {
        Ok(Self(raw))
    }

    fn accepts(ty: &Type) -> bool {
        matches!(*ty, Type::BYTEA | Type::MACADDR | Type::MACADDR8)
    }
}

/// A cell read as text: a text type, or one that PostgreSQL prints and that has
/// no Rust type here, such as a native enum or `macaddr`. An expression of
/// such a type decodes as `String`.
struct Text(String);

impl<'a> FromSql<'a> for Text {
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn core::error::Error + Sync + Send>> {
        if String::accepts(ty) {
            return String::from_sql(ty, raw).map(Self);
        }
        text::text(ty, raw).map(Self)
    }

    fn accepts(ty: &Type) -> bool {
        String::accepts(ty) || text::is_readable(ty)
    }
}

/// An INTERVAL cell without months, whose length varies: whole seconds and
/// the nanoseconds of the same sign after them.
#[cfg(any(feature = "chrono", feature = "time"))]
struct ExactInterval {
    seconds: i64,
    nanoseconds: i32,
}

#[cfg(any(feature = "chrono", feature = "time"))]
impl<'a> FromSql<'a> for ExactInterval {
    fn from_sql(
        _: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn core::error::Error + Sync + Send>> {
        let Ok([micros @ .., d0, d1, d2, d3, m0, m1, m2, m3]) = <[u8; 16]>::try_from(raw) else {
            return Err("an interval has 16 bytes".into());
        };
        let micros = i64::from_be_bytes(micros);
        let days = i64::from(i32::from_be_bytes([d0, d1, d2, d3]));
        let months = i32::from_be_bytes([m0, m1, m2, m3]);
        if [i32::MIN, i32::MAX].contains(&months) {
            return Err("an infinite interval has no length; read it as `String`".into());
        }
        if months != 0 {
            return Err(
                "an interval of months or years has no fixed length; read it as `String`".into(),
            );
        }
        let micros = i128::from(micros) + i128::from(days) * 86_400_000_000;
        Ok(Self {
            seconds: i64::try_from(micros / 1_000_000)?,
            nanoseconds: i32::try_from(micros % 1_000_000 * 1000)?,
        })
    }

    fn accepts(ty: &Type) -> bool {
        *ty == Type::INTERVAL
    }
}

#[cfg(feature = "chrono")]
impl From<ExactInterval> for chrono::Duration {
    fn from(interval: ExactInterval) -> Self {
        Self::seconds(interval.seconds) + Self::nanoseconds(interval.nanoseconds.into())
    }
}

#[cfg(feature = "time")]
impl From<ExactInterval> for time::Duration {
    fn from(interval: ExactInterval) -> Self {
        Self::new(interval.seconds, interval.nanoseconds)
    }
}

/// The address of an INET cell without a netmask.
#[cfg(feature = "cidr")]
struct Host(core::net::IpAddr);

#[cfg(feature = "cidr")]
impl<'a> FromSql<'a> for Host {
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn core::error::Error + Sync + Send>> {
        let net = cidr::IpInet::from_sql(ty, raw)?;
        if !net.is_host_address() {
            return Err("an address with a netmask; read it as `cidr::IpInet`".into());
        }
        Ok(Self(net.address()))
    }

    fn accepts(ty: &Type) -> bool {
        cidr::IpInet::accepts(ty)
    }
}

#[cfg(feature = "cidr")]
impl From<Host> for core::net::IpAddr {
    fn from(host: Host) -> Self {
        host.0
    }
}

/// Copies a cell's bytes into `[u8; N]`, rejecting any other length.
fn fixed_size_bytes<const N: usize>(bytes: &[u8]) -> Result<[u8; N], DrizzleError> {
    <[u8; N]>::try_from(bytes).map_err(|_| {
        DrizzleError::ConversionError(
            crate::prelude::format!("expected {N} bytes for [u8; {N}], got {}", bytes.len()).into(),
        )
    })
}

/// The impls for each value type, and for arrays of it with and without NULLs.
macro_rules! postgres_leaf_impls {
    ($row_ty:ty; $($ty:ty),* $(,)?) => {
        $(postgres_leaf_impls!(@leaf $row_ty; $ty, Vec<$ty>, Vec<Option<$ty>>);)*
    };
    // Read as `$cell` and converted.
    (@via $row_ty:ty; $($ty:ty = $cell:ty, $convert:expr;)*) => { $(
        impl FromDrizzleRow<$row_ty> for $ty {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql::<$cell>(row, offset).map($convert)
            }
        }
        impl FromDrizzleRow<$row_ty> for Option<$ty> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql::<Option<$cell>>(row, offset)
                    .map(|cell| cell.map($convert))
            }
        }
    )* };
    // Read as `$cell`, also in arrays.
    (@from $row_ty:ty; $cell:ty => $($ty:ty),*) => {
        postgres_leaf_impls!(
            @via $row_ty;
            $(
                $ty = $cell, Into::into;
                Vec<$ty> = Vec<$cell>, |cells| cells.into_iter().map(Into::into).collect();
                Vec<Option<$ty>> = Vec<Option<$cell>>, |cells| {
                    cells.into_iter().map(|cell| cell.map(Into::into)).collect()
                };
            )*
        );
    };
    (@leaf $row_ty:ty; $($ty:ty),*) => { $(
        impl FromDrizzleRow<$row_ty> for $ty {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql(row, offset)
            }
        }
        impl FromDrizzleRow<$row_ty> for Option<$ty> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql(row, offset)
            }
        }
    )* };
}

/// Emits every `FromDrizzleRow` leaf impl and the composite
/// `Option<T: NullProbeRow<R>>` impl for `$row_ty`. Invoked once per enabled
/// postgres-flavored driver.
macro_rules! impl_postgres_value_row {
    ($row_ty:ty) => {
        postgres_leaf_impls!(
            $row_ty;
            i8, i16, i32, i64, f32, f64, bool, Vec<u8>,
        );
        postgres_leaf_impls!(
            @via $row_ty;
            String = Text, |cell| cell.0;
            Vec<String> = Vec<Text>, |cells| cells.into_iter().map(|cell| cell.0).collect();
            Vec<Option<String>> = Vec<Option<Text>>, |cells| {
                cells.into_iter().map(|cell| cell.map(|cell| cell.0)).collect()
            };
        );

        #[cfg(feature = "uuid")]
        postgres_leaf_impls!($row_ty; uuid::Uuid);

        #[cfg(feature = "chrono")]
        postgres_leaf_impls!(
            $row_ty;
            chrono::NaiveDate, chrono::NaiveTime, chrono::NaiveDateTime,
            chrono::DateTime<chrono::Utc>,
        );

        #[cfg(feature = "time")]
        postgres_leaf_impls!(
            $row_ty;
            time::Date, time::Time, time::PrimitiveDateTime, time::OffsetDateTime,
        );

        #[cfg(feature = "chrono")]
        postgres_leaf_impls!(@from $row_ty; ExactInterval => chrono::Duration);

        #[cfg(feature = "time")]
        postgres_leaf_impls!(@from $row_ty; ExactInterval => time::Duration);

        #[cfg(feature = "jiff")]
        postgres_leaf_impls!(
            $row_ty;
            jiff::civil::Date, jiff::civil::Time, jiff::civil::DateTime, jiff::Timestamp,
        );

        #[cfg(feature = "serde")]
        postgres_leaf_impls!($row_ty; serde_json::Value);

        // A JSON column read on its own (`select(t.meta)`) decodes through
        // `Json<T>`, so the payload type needs no impls. `json` and `jsonb`
        // both decode through the driver's JSON codec.
        #[cfg(feature = "serde")]
        impl<T: serde::de::DeserializeOwned> FromDrizzleRow<$row_ty> for crate::json::Json<T> {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql::<DriverJson<T>>(row, offset)
                    .map(|DriverJson(value)| crate::json::Json(value))
            }
        }

        #[cfg(feature = "serde")]
        impl<T: serde::de::DeserializeOwned> NullProbeRow<$row_ty> for crate::json::Json<T> {
            fn is_null_at(row: &$row_ty, offset: usize) -> Result<bool, DrizzleError> {
                // `IgnoredAny` validates the document without building it.
                <$row_ty as PostgresValueRow>::try_get_from_sql::<
                    Option<DriverJson<serde::de::IgnoredAny>>,
                >(row, offset)
                .map(|value| value.is_none())
            }
        }

        #[cfg(feature = "rust-decimal")]
        postgres_leaf_impls!($row_ty; rust_decimal::Decimal);

        #[cfg(feature = "cidr")]
        postgres_leaf_impls!($row_ty; cidr::IpInet, cidr::IpCidr);

        #[cfg(feature = "cidr")]
        postgres_leaf_impls!(@from $row_ty; Host => core::net::IpAddr);

        #[cfg(feature = "geo-types")]
        postgres_leaf_impls!(
            $row_ty;
            geo_types::Point<f64>,
            geo_types::LineString<f64>,
            geo_types::Rect<f64>,
        );

        #[cfg(feature = "bit-vec")]
        postgres_leaf_impls!($row_ty; bit_vec::BitVec);

        // `Option<[u8; N]>` goes through the `Option<T: NullProbeRow>` impl.
        impl<const N: usize> FromDrizzleRow<$row_ty> for [u8; N] {
            const COLUMN_COUNT: usize = 1;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                let RawBytes(bytes) =
                    <$row_ty as PostgresValueRow>::try_get_from_sql(row, offset)?;
                fixed_size_bytes(bytes)
            }
        }

        impl<const N: usize> NullProbeRow<$row_ty> for [u8; N] {
            fn is_null_at(row: &$row_ty, offset: usize) -> Result<bool, DrizzleError> {
                <$row_ty as PostgresValueRow>::try_get_from_sql::<Option<AnyNullProbe>>(row, offset)
                    .map(|probe| probe.is_none())
            }
        }

        // Bound to a concrete row type so that it can stand beside the
        // `Option<ConcreteT>` impls above.
        impl<T> FromDrizzleRow<$row_ty> for Option<T>
        where
            T: NullProbeRow<$row_ty>,
        {
            const COLUMN_COUNT: usize = T::COLUMN_COUNT;
            fn from_row_at(row: &$row_ty, offset: usize) -> Result<Self, DrizzleError> {
                if T::is_null_at(row, offset)? {
                    return Ok(None);
                }
                T::from_row_at(row, offset).map(Some)
            }
        }
    };
}

/// A driver's error for a column it could not read, with its causes: the
/// error itself only names the column.
#[doc(hidden)]
#[must_use]
pub fn column_error(error: &dyn core::error::Error) -> DrizzleError {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        message.push_str(": ");
        message.push_str(&error.to_string());
        cause = error.source();
    }
    DrizzleError::ConversionError(message.into())
}

#[cfg(feature = "tokio-postgres")]
impl PostgresValueRow for ::tokio_postgres::Row {
    fn try_get_from_sql<'a, T>(&'a self, offset: usize) -> Result<T, DrizzleError>
    where
        T: FromSql<'a>,
    {
        self.try_get(offset).map_err(|error| column_error(&error))
    }
}

#[cfg(feature = "tokio-postgres")]
impl_postgres_value_row!(::tokio_postgres::Row);

#[cfg(all(feature = "postgres-sync", not(feature = "tokio-postgres")))]
impl PostgresValueRow for ::postgres::Row {
    fn try_get_from_sql<'a, T>(&'a self, offset: usize) -> Result<T, DrizzleError>
    where
        T: FromSql<'a>,
    {
        self.try_get(offset).map_err(|error| column_error(&error))
    }
}

#[cfg(all(feature = "postgres-sync", not(feature = "tokio-postgres")))]
impl_postgres_value_row!(::postgres::Row);
