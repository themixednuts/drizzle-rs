use crate::dialect::{MySQLDialect, PostgresDialect, SQLiteDialect};
use crate::expr::Null;
use crate::traits::SQLParam;
use crate::types::{Assignable, DataType};

#[cfg(any(feature = "alloc", feature = "std"))]
use crate::prelude::{Arc, Box, Cow, Rc, String, Vec};

/// The SQL type a Rust value has when bound in dialect `D`.
///
/// For example `i64` is `Integer` on SQLite and `Int8` on PostgreSQL.
pub trait ValueTypeForDialect<D> {
    /// The SQL type marker.
    type SQLType: DataType;
}

/// A Rust value that can be bound to a placeholder of the SQL type `Expected`
/// and the nullability `Nullable`.
///
/// Implemented for every `T` that converts into `V` and whose
/// [`ValueTypeForDialect`] type can be stored in `Expected`. Where a value can
/// be NULL, `Option<T>` is accepted too, and `None` binds NULL. Used by
/// [`TypedPlaceholder::bind`](crate::TypedPlaceholder::bind).
///
/// `Kind` tells the two implementations apart; the compiler infers it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot bind to a `{Expected}` placeholder",
    label = "bind a value of the placeholder column's type",
    note = "an `Option` binds only to the placeholder of a nullable column"
)]
pub trait BindValue<'a, V: SQLParam, Expected: DataType, Nullable, Kind>: Sized {
    /// Converts the value into the dialect's value type.
    fn into_bind_value(self) -> V;
}

/// The `Kind` of a [`BindValue`] that is there.
#[doc(hidden)]
pub struct BindSome;

/// The `Kind` of a [`BindValue`] that is an `Option`.
#[doc(hidden)]
pub struct BindOption;

impl<V, Expected, Nullable, T> BindValue<'_, V, Expected, Nullable, BindSome> for T
where
    V: SQLParam + From<T>,
    Expected: DataType + Assignable<<T as ValueTypeForDialect<V::DialectMarker>>::SQLType>,
    T: ValueTypeForDialect<V::DialectMarker>,
{
    fn into_bind_value(self) -> V {
        V::from(self)
    }
}

impl<V, Expected, T> BindValue<'_, V, Expected, Null, BindOption> for Option<T>
where
    V: SQLParam + From<Self>,
    Expected: DataType + Assignable<<T as ValueTypeForDialect<V::DialectMarker>>::SQLType>,
    T: ValueTypeForDialect<V::DialectMarker>,
{
    fn into_bind_value(self) -> V {
        V::from(self)
    }
}

// =============================================================================
// ValueTypeForDialect impl generator
// =============================================================================

/// Declare `ValueTypeForDialect<$dialect>::SQLType = $sql` for one or more types.
macro_rules! impl_value_type {
    ($dialect:ty, $sql:ty => $($ty:ty),+ $(,)?) => {
        $(
            impl ValueTypeForDialect<$dialect> for $ty {
                type SQLType = $sql;
            }
        )+
    };
}

/// Same as `impl_value_type!`, but for types generic over `const N: usize`.
///
/// Used by optional containers and by fixed-size arrays supported by MySQL.
macro_rules! impl_value_type_const_n {
    ($dialect:ty, $sql:ty => $($ty:ty),+ $(,)?) => {
        $(
            impl<const N: usize> ValueTypeForDialect<$dialect> for $ty {
                type SQLType = $sql;
            }
        )+
    };
}

// =============================================================================
// SQLite mappings
// =============================================================================

use drizzle_types::sqlite::types as sqlite_ty;

impl_value_type!(SQLiteDialect, sqlite_ty::Integer =>
    i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, bool);

impl_value_type!(SQLiteDialect, sqlite_ty::Real => f32, f64);

impl_value_type!(SQLiteDialect, sqlite_ty::Text => &str);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(SQLiteDialect, sqlite_ty::Text =>
    Cow<'_, str>,
    String,
    Box<String>,
    Rc<String>,
    Arc<String>,
    Box<str>,
    Rc<str>,
    Arc<str>,
);

impl_value_type!(SQLiteDialect, sqlite_ty::Text => compact_str::CompactString);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(SQLiteDialect, sqlite_ty::Text => arrayvec::ArrayString<N>);

impl_value_type!(SQLiteDialect, sqlite_ty::Blob => &[u8]);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(SQLiteDialect, sqlite_ty::Blob =>
    Cow<'_, [u8]>,
    Vec<u8>,
    Box<Vec<u8>>,
    Rc<Vec<u8>>,
    Arc<Vec<u8>>,
);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(SQLiteDialect, sqlite_ty::Blob => arrayvec::ArrayVec<u8, N>);

#[cfg(feature = "bytes")]
impl_value_type!(SQLiteDialect, sqlite_ty::Blob => bytes::Bytes, bytes::BytesMut);

#[cfg(feature = "smallvec-types")]
impl_value_type_const_n!(SQLiteDialect, sqlite_ty::Blob => smallvec::SmallVec<[u8; N]>);

#[cfg(feature = "uuid")]
impl_value_type!(SQLiteDialect, sqlite_ty::Blob => uuid::Uuid, &uuid::Uuid);

#[cfg(feature = "chrono")]
impl_value_type!(SQLiteDialect, sqlite_ty::Text =>
    chrono::NaiveDate,
    chrono::NaiveTime,
    chrono::NaiveDateTime,
    chrono::DateTime<chrono::FixedOffset>,
    chrono::DateTime<chrono::Utc>,
    chrono::Duration,
);

#[cfg(feature = "time")]
impl_value_type!(SQLiteDialect, sqlite_ty::Text =>
    time::Date,
    time::Time,
    time::PrimitiveDateTime,
    time::OffsetDateTime,
    time::Duration,
);

#[cfg(feature = "jiff")]
impl_value_type!(SQLiteDialect, sqlite_ty::Text =>
    jiff::civil::Date,
    jiff::civil::Time,
    jiff::civil::DateTime,
    jiff::Timestamp,
);

#[cfg(feature = "rust-decimal")]
impl_value_type!(SQLiteDialect, sqlite_ty::Text =>
    rust_decimal::Decimal,
    &rust_decimal::Decimal,
);

#[cfg(feature = "serde")]
impl_value_type!(SQLiteDialect, sqlite_ty::Text => serde_json::Value);

// =============================================================================
// Postgres mappings
// =============================================================================

use drizzle_types::postgres::types as pg_ty;

impl_value_type!(PostgresDialect, pg_ty::Int2 => i8, i16, u8);
impl_value_type!(PostgresDialect, pg_ty::Int4 => i32, u16);
impl_value_type!(PostgresDialect, pg_ty::Int8 => i64, u32, u64, isize, usize);
impl_value_type!(PostgresDialect, pg_ty::Float4 => f32);
impl_value_type!(PostgresDialect, pg_ty::Float8 => f64);
impl_value_type!(PostgresDialect, pg_ty::Boolean => bool);

impl_value_type!(PostgresDialect, pg_ty::Text => &str);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(PostgresDialect, pg_ty::Text =>
    Cow<'_, str>,
    String,
    Box<String>,
    Rc<String>,
    Arc<String>,
    Box<str>,
    Rc<str>,
    Arc<str>,
);

#[cfg(feature = "compact-str")]
impl_value_type!(PostgresDialect, pg_ty::Text => compact_str::CompactString);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(PostgresDialect, pg_ty::Text => arrayvec::ArrayString<N>);

impl_value_type!(PostgresDialect, pg_ty::Bytea => &[u8]);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(PostgresDialect, pg_ty::Bytea =>
    Cow<'_, [u8]>,
    Vec<u8>,
    Box<Vec<u8>>,
    Rc<Vec<u8>>,
    Arc<Vec<u8>>,
);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(PostgresDialect, pg_ty::Bytea => arrayvec::ArrayVec<u8, N>);

impl_value_type_const_n!(PostgresDialect, pg_ty::Bytea => [u8; N]);

#[cfg(feature = "bytes")]
impl_value_type!(PostgresDialect, pg_ty::Bytea => bytes::Bytes, bytes::BytesMut);

#[cfg(feature = "smallvec-types")]
impl_value_type_const_n!(PostgresDialect, pg_ty::Bytea => smallvec::SmallVec<[u8; N]>);

#[cfg(feature = "uuid")]
impl_value_type!(PostgresDialect, pg_ty::Uuid => uuid::Uuid, &uuid::Uuid);

#[cfg(feature = "rust-decimal")]
impl_value_type!(PostgresDialect, pg_ty::Numeric =>
    rust_decimal::Decimal,
    &rust_decimal::Decimal,
);

#[cfg(feature = "serde")]
impl_value_type!(PostgresDialect, pg_ty::Json => serde_json::Value);

#[cfg(feature = "chrono")]
impl_value_type!(PostgresDialect, pg_ty::Date => chrono::NaiveDate);
#[cfg(feature = "chrono")]
impl_value_type!(PostgresDialect, pg_ty::Time => chrono::NaiveTime);
#[cfg(feature = "chrono")]
impl_value_type!(PostgresDialect, pg_ty::Timestamp => chrono::NaiveDateTime);
#[cfg(feature = "chrono")]
impl_value_type!(PostgresDialect, pg_ty::Timestamptz =>
    chrono::DateTime<chrono::FixedOffset>,
    chrono::DateTime<chrono::Utc>,
);
#[cfg(feature = "chrono")]
impl_value_type!(PostgresDialect, pg_ty::Interval => chrono::Duration);

#[cfg(feature = "time")]
impl_value_type!(PostgresDialect, pg_ty::Date => time::Date);
#[cfg(feature = "time")]
impl_value_type!(PostgresDialect, pg_ty::Time => time::Time);
#[cfg(feature = "time")]
impl_value_type!(PostgresDialect, pg_ty::Timestamp => time::PrimitiveDateTime);
#[cfg(feature = "time")]
impl_value_type!(PostgresDialect, pg_ty::Timestamptz => time::OffsetDateTime);
#[cfg(feature = "time")]
impl_value_type!(PostgresDialect, pg_ty::Interval => time::Duration);

#[cfg(feature = "jiff")]
impl_value_type!(PostgresDialect, pg_ty::Date => jiff::civil::Date);
#[cfg(feature = "jiff")]
impl_value_type!(PostgresDialect, pg_ty::Time => jiff::civil::Time);
#[cfg(feature = "jiff")]
impl_value_type!(PostgresDialect, pg_ty::Timestamp => jiff::civil::DateTime);
#[cfg(feature = "jiff")]
impl_value_type!(PostgresDialect, pg_ty::Timestamptz => jiff::Timestamp);

#[cfg(feature = "cidr")]
impl_value_type!(PostgresDialect, pg_ty::Inet => cidr::IpInet, core::net::IpAddr);
#[cfg(feature = "cidr")]
impl_value_type!(PostgresDialect, pg_ty::Cidr => cidr::IpCidr);

#[cfg(feature = "geo-types")]
impl_value_type!(PostgresDialect, pg_ty::Point => geo_types::Point<f64>);
#[cfg(feature = "geo-types")]
impl_value_type!(PostgresDialect, pg_ty::LineString => geo_types::LineString<f64>);
#[cfg(feature = "geo-types")]
impl_value_type!(PostgresDialect, pg_ty::Rect => geo_types::Rect<f64>);

#[cfg(feature = "bit-vec")]
impl_value_type!(PostgresDialect, pg_ty::BitString => bit_vec::BitVec);

/// Declares `Vec<T>` an array of the type of `T`.
#[cfg(any(feature = "alloc", feature = "std"))]
macro_rules! impl_array_type {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl<'a> ValueTypeForDialect<PostgresDialect> for Vec<$ty> {
                type SQLType = drizzle_types::Array<
                    <$ty as ValueTypeForDialect<PostgresDialect>>::SQLType,
                >;
            }
        )+
    };
}

#[cfg(any(feature = "alloc", feature = "std"))]
mod postgres_arrays {
    use super::{PostgresDialect, String, ValueTypeForDialect, Vec};

    impl_array_type!(String, &'a str, i16, i32, i64, f32, f64, bool);
    #[cfg(feature = "uuid")]
    impl_array_type!(uuid::Uuid);
    #[cfg(feature = "chrono")]
    impl_array_type!(
        chrono::NaiveDate,
        chrono::NaiveTime,
        chrono::NaiveDateTime,
        chrono::DateTime<chrono::Utc>,
        chrono::DateTime<chrono::FixedOffset>,
        chrono::Duration,
    );
    #[cfg(feature = "time")]
    impl_array_type!(
        time::Date,
        time::Time,
        time::PrimitiveDateTime,
        time::OffsetDateTime,
        time::Duration,
    );
    #[cfg(feature = "jiff")]
    impl_array_type!(
        jiff::civil::Date,
        jiff::civil::Time,
        jiff::civil::DateTime,
        jiff::Timestamp,
    );
    #[cfg(feature = "rust-decimal")]
    impl_array_type!(rust_decimal::Decimal);
    #[cfg(feature = "cidr")]
    impl_array_type!(cidr::IpInet, core::net::IpAddr, cidr::IpCidr);
    #[cfg(feature = "geo-types")]
    impl_array_type!(
        geo_types::Point<f64>,
        geo_types::LineString<f64>,
        geo_types::Rect<f64>,
    );
    #[cfg(feature = "bit-vec")]
    impl_array_type!(bit_vec::BitVec);
}

// =============================================================================
// MySQL mappings
// =============================================================================

use drizzle_types::mysql::types as mysql_ty;

impl_value_type!(MySQLDialect, mysql_ty::TinyInt => i8);
impl_value_type!(MySQLDialect, mysql_ty::SmallInt => i16);
impl_value_type!(MySQLDialect, mysql_ty::Int => i32);
impl_value_type!(MySQLDialect, mysql_ty::BigInt => i64, isize);
impl_value_type!(MySQLDialect, mysql_ty::TinyIntUnsigned => u8);
impl_value_type!(MySQLDialect, mysql_ty::SmallIntUnsigned => u16);
impl_value_type!(MySQLDialect, mysql_ty::IntUnsigned => u32);
impl_value_type!(MySQLDialect, mysql_ty::BigIntUnsigned => u64, usize);
impl_value_type!(MySQLDialect, mysql_ty::Float => f32);
impl_value_type!(MySQLDialect, mysql_ty::Double => f64);
impl_value_type!(MySQLDialect, mysql_ty::Boolean => bool);

impl_value_type!(MySQLDialect, mysql_ty::Text => &str);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(MySQLDialect, mysql_ty::Text =>
    Cow<'_, str>,
    String,
    Box<String>,
    Rc<String>,
    Arc<String>,
    Box<str>,
    Rc<str>,
    Arc<str>,
);

#[cfg(feature = "compact-str")]
impl_value_type!(MySQLDialect, mysql_ty::Text => compact_str::CompactString);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(MySQLDialect, mysql_ty::Varchar => arrayvec::ArrayString<N>);

impl_value_type!(MySQLDialect, mysql_ty::Blob => &[u8]);

#[cfg(any(feature = "alloc", feature = "std"))]
impl_value_type!(MySQLDialect, mysql_ty::Blob =>
    Cow<'_, [u8]>,
    Vec<u8>,
    Box<Vec<u8>>,
    Rc<Vec<u8>>,
    Arc<Vec<u8>>,
);

#[cfg(feature = "arrayvec")]
impl_value_type_const_n!(MySQLDialect, mysql_ty::Varbinary => arrayvec::ArrayVec<u8, N>);

impl_value_type_const_n!(MySQLDialect, mysql_ty::Binary => [u8; N]);
impl_value_type_const_n!(MySQLDialect, mysql_ty::Char => [char; N]);

#[cfg(feature = "bytes")]
impl_value_type!(MySQLDialect, mysql_ty::Blob => bytes::Bytes, bytes::BytesMut);

#[cfg(feature = "smallvec-types")]
impl_value_type_const_n!(MySQLDialect, mysql_ty::Blob => smallvec::SmallVec<[u8; N]>);

#[cfg(feature = "uuid")]
impl_value_type!(MySQLDialect, mysql_ty::Binary => uuid::Uuid, &uuid::Uuid);

#[cfg(feature = "rust-decimal")]
impl_value_type!(MySQLDialect, mysql_ty::Decimal =>
    rust_decimal::Decimal,
    &rust_decimal::Decimal,
);

#[cfg(feature = "serde")]
impl_value_type!(MySQLDialect, mysql_ty::Json => serde_json::Value);

#[cfg(feature = "chrono")]
impl_value_type!(MySQLDialect, mysql_ty::Date => chrono::NaiveDate);
#[cfg(feature = "chrono")]
impl_value_type!(MySQLDialect, mysql_ty::Time => chrono::NaiveTime);
#[cfg(feature = "chrono")]
impl_value_type!(MySQLDialect, mysql_ty::DateTime => chrono::NaiveDateTime);
#[cfg(feature = "chrono")]
impl_value_type!(MySQLDialect, mysql_ty::Timestamp =>
    chrono::DateTime<chrono::FixedOffset>,
    chrono::DateTime<chrono::Utc>,
);

#[cfg(feature = "time")]
impl_value_type!(MySQLDialect, mysql_ty::Date => time::Date);
#[cfg(feature = "time")]
impl_value_type!(MySQLDialect, mysql_ty::Time => time::Time);
#[cfg(feature = "time")]
impl_value_type!(MySQLDialect, mysql_ty::DateTime => time::PrimitiveDateTime);
#[cfg(feature = "time")]
impl_value_type!(MySQLDialect, mysql_ty::Timestamp => time::OffsetDateTime);

#[cfg(feature = "jiff")]
impl_value_type!(MySQLDialect, mysql_ty::Date => jiff::civil::Date);
#[cfg(feature = "jiff")]
impl_value_type!(MySQLDialect, mysql_ty::Time => jiff::civil::Time);
#[cfg(feature = "jiff")]
impl_value_type!(MySQLDialect, mysql_ty::DateTime => jiff::civil::DateTime);
#[cfg(feature = "jiff")]
impl_value_type!(MySQLDialect, mysql_ty::Timestamp => jiff::Timestamp);
