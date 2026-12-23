#[cfg(feature = "postgres-sync")]
pub const fn postgres_sync_param_type(
    value: &drizzle_postgres::values::PostgresValue<'_>,
) -> Option<postgres::types::Type> {
    use drizzle_postgres::values::PostgresValue;
    use postgres::types::Type;

    match value {
        PostgresValue::Smallint(_) => Some(Type::INT2),
        PostgresValue::Integer(_) => Some(Type::INT4),
        PostgresValue::Bigint(_) => Some(Type::INT8),
        PostgresValue::Real(_) => Some(Type::FLOAT4),
        PostgresValue::DoublePrecision(_) => Some(Type::FLOAT8),
        #[cfg(feature = "rust-decimal")]
        PostgresValue::Numeric(_) => Some(Type::NUMERIC),
        PostgresValue::Text(_) => Some(Type::TEXT),
        PostgresValue::Bytea(_) => Some(Type::BYTEA),
        PostgresValue::Boolean(_) => Some(Type::BOOL),
        #[cfg(feature = "uuid")]
        PostgresValue::Uuid(_) => Some(Type::UUID),
        #[cfg(feature = "serde")]
        PostgresValue::Json(_) => Some(Type::JSON),
        #[cfg(feature = "serde")]
        PostgresValue::Jsonb(_) => Some(Type::JSONB),
        #[cfg(feature = "chrono")]
        PostgresValue::Date(_) => Some(Type::DATE),
        #[cfg(feature = "chrono")]
        PostgresValue::Time(_) => Some(Type::TIME),
        #[cfg(feature = "chrono")]
        PostgresValue::Timestamp(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "chrono")]
        PostgresValue::TimestampTz(_) => Some(Type::TIMESTAMPTZ),
        #[cfg(feature = "chrono")]
        PostgresValue::Interval(_) => Some(Type::INTERVAL),
        #[cfg(feature = "cidr")]
        PostgresValue::Inet(_) => Some(Type::INET),
        #[cfg(feature = "cidr")]
        PostgresValue::Cidr(_) => Some(Type::CIDR),
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr(_) => Some(Type::MACADDR),
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr8(_) => Some(Type::MACADDR8),
        #[cfg(feature = "geo-types")]
        PostgresValue::Point(_) => Some(Type::POINT),
        #[cfg(feature = "geo-types")]
        PostgresValue::LineString(_) => Some(Type::PATH),
        #[cfg(feature = "geo-types")]
        PostgresValue::Rect(_) => Some(Type::BOX),
        #[cfg(feature = "bit-vec")]
        PostgresValue::BitVec(_) => Some(Type::VARBIT),
        #[cfg(feature = "time")]
        PostgresValue::TimeDate(_) => Some(Type::DATE),
        #[cfg(feature = "time")]
        PostgresValue::TimeTime(_) => Some(Type::TIME),
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestamp(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestampTz(_) => Some(Type::TIMESTAMPTZ),
        #[cfg(feature = "time")]
        PostgresValue::TimeInterval(_) => Some(Type::INTERVAL),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDate(_) => Some(Type::DATE),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTime(_) => Some(Type::TIME),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDateTime(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTimestamp(_) => Some(Type::TIMESTAMPTZ),
        PostgresValue::Null | PostgresValue::Enum(_) | PostgresValue::Array(_) => None,
    }
}

#[cfg(any(feature = "tokio-postgres", feature = "hyperdrive"))]
pub const fn tokio_postgres_param_type(
    value: &drizzle_postgres::values::PostgresValue<'_>,
) -> Option<tokio_postgres::types::Type> {
    use drizzle_postgres::values::PostgresValue;
    use tokio_postgres::types::Type;

    match value {
        PostgresValue::Smallint(_) => Some(Type::INT2),
        PostgresValue::Integer(_) => Some(Type::INT4),
        PostgresValue::Bigint(_) => Some(Type::INT8),
        PostgresValue::Real(_) => Some(Type::FLOAT4),
        PostgresValue::DoublePrecision(_) => Some(Type::FLOAT8),
        #[cfg(feature = "rust-decimal")]
        PostgresValue::Numeric(_) => Some(Type::NUMERIC),
        PostgresValue::Text(_) => Some(Type::TEXT),
        PostgresValue::Bytea(_) => Some(Type::BYTEA),
        PostgresValue::Boolean(_) => Some(Type::BOOL),
        #[cfg(feature = "uuid")]
        PostgresValue::Uuid(_) => Some(Type::UUID),
        #[cfg(feature = "serde")]
        PostgresValue::Json(_) => Some(Type::JSON),
        #[cfg(feature = "serde")]
        PostgresValue::Jsonb(_) => Some(Type::JSONB),
        #[cfg(feature = "chrono")]
        PostgresValue::Date(_) => Some(Type::DATE),
        #[cfg(feature = "chrono")]
        PostgresValue::Time(_) => Some(Type::TIME),
        #[cfg(feature = "chrono")]
        PostgresValue::Timestamp(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "chrono")]
        PostgresValue::TimestampTz(_) => Some(Type::TIMESTAMPTZ),
        #[cfg(feature = "chrono")]
        PostgresValue::Interval(_) => Some(Type::INTERVAL),
        #[cfg(feature = "cidr")]
        PostgresValue::Inet(_) => Some(Type::INET),
        #[cfg(feature = "cidr")]
        PostgresValue::Cidr(_) => Some(Type::CIDR),
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr(_) => Some(Type::MACADDR),
        #[cfg(feature = "cidr")]
        PostgresValue::MacAddr8(_) => Some(Type::MACADDR8),
        #[cfg(feature = "geo-types")]
        PostgresValue::Point(_) => Some(Type::POINT),
        #[cfg(feature = "geo-types")]
        PostgresValue::LineString(_) => Some(Type::PATH),
        #[cfg(feature = "geo-types")]
        PostgresValue::Rect(_) => Some(Type::BOX),
        #[cfg(feature = "bit-vec")]
        PostgresValue::BitVec(_) => Some(Type::VARBIT),
        #[cfg(feature = "time")]
        PostgresValue::TimeDate(_) => Some(Type::DATE),
        #[cfg(feature = "time")]
        PostgresValue::TimeTime(_) => Some(Type::TIME),
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestamp(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "time")]
        PostgresValue::TimeTimestampTz(_) => Some(Type::TIMESTAMPTZ),
        #[cfg(feature = "time")]
        PostgresValue::TimeInterval(_) => Some(Type::INTERVAL),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDate(_) => Some(Type::DATE),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTime(_) => Some(Type::TIME),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffDateTime(_) => Some(Type::TIMESTAMP),
        #[cfg(feature = "jiff")]
        PostgresValue::JiffTimestamp(_) => Some(Type::TIMESTAMPTZ),
        PostgresValue::Null | PostgresValue::Enum(_) | PostgresValue::Array(_) => None,
    }
}

/// Parameters of unnamed statements, which a handle in pooler mode runs.
///
/// An unnamed statement is parsed, bound and run in one round trip, so the
/// server never describes its parameters: each value carries its type up
/// front. That is the value's own type, an array type taken from the
/// elements, or the unspecified type (OID 0) for a `NULL`, an enum label, or
/// an array of text, enum labels or `NULL`s, which the server infers from the
/// statement as it would for a named one.
#[cfg(any(
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive"
))]
pub(crate) mod unnamed {
    use drizzle_postgres::values::PostgresValue;
    use smallvec::SmallVec;

    #[cfg(feature = "postgres-sync")]
    use super::postgres_sync_param_type as param_type;
    #[cfg(not(feature = "postgres-sync"))]
    use super::tokio_postgres_param_type as param_type;
    #[cfg(feature = "postgres-sync")]
    use postgres::types::{Kind, ToSql, Type};
    #[cfg(not(feature = "postgres-sync"))]
    use tokio_postgres::types::{Kind, ToSql, Type};

    /// Element types whose arrays `PostgresValue` encodes in binary.
    const ARRAY_TYPES: [(Type, Type); 18] = [
        (Type::INT2, Type::INT2_ARRAY),
        (Type::INT4, Type::INT4_ARRAY),
        (Type::INT8, Type::INT8_ARRAY),
        (Type::FLOAT4, Type::FLOAT4_ARRAY),
        (Type::FLOAT8, Type::FLOAT8_ARRAY),
        (Type::NUMERIC, Type::NUMERIC_ARRAY),
        (Type::BYTEA, Type::BYTEA_ARRAY),
        (Type::BOOL, Type::BOOL_ARRAY),
        (Type::UUID, Type::UUID_ARRAY),
        (Type::JSON, Type::JSON_ARRAY),
        (Type::JSONB, Type::JSONB_ARRAY),
        (Type::DATE, Type::DATE_ARRAY),
        (Type::TIME, Type::TIME_ARRAY),
        (Type::TIMESTAMP, Type::TIMESTAMP_ARRAY),
        (Type::TIMESTAMPTZ, Type::TIMESTAMPTZ_ARRAY),
        (Type::INET, Type::INET_ARRAY),
        (Type::CIDR, Type::CIDR_ARRAY),
        (Type::VARBIT, Type::VARBIT_ARRAY),
    ];

    /// Pairs each value with the type its unnamed statement declares.
    pub(crate) fn params<'p>(
        params: &[&'p PostgresValue<'_>],
    ) -> SmallVec<[(&'p (dyn ToSql + Sync), Type); 8]> {
        params
            .iter()
            .map(|&value| (value as &(dyn ToSql + Sync), declared_type(value)))
            .collect()
    }

    fn declared_type(value: &PostgresValue<'_>) -> Type {
        match value {
            PostgresValue::Array(elements) => array_type(elements),
            other => param_type(other),
        }
        .unwrap_or_else(|| Type::new("unspecified".into(), 0, Kind::Pseudo, "pg_catalog".into()))
    }

    /// The array type of the first non-`NULL` element, looking through nested
    /// arrays, which share their element's array type. Text and enum labels
    /// are left to the server, since either may fill an enum array.
    fn array_type(elements: &[PostgresValue<'_>]) -> Option<Type> {
        match elements.iter().find(|element| !element.is_null())? {
            PostgresValue::Array(inner) => array_type(inner),
            element => {
                let element = param_type(element)?;
                ARRAY_TYPES
                    .iter()
                    .find(|(scalar, _)| *scalar == element)
                    .map(|(_, array)| array.clone())
            }
        }
    }
}

/// Parameters of named (cached) statements, which every other handle runs.
///
/// A value whose binary form depends on its type declares that type, so the
/// server never reads an `i32` as the `bigint` it would infer. The rest are
/// left to the server.
#[cfg(any(
    feature = "postgres-sync",
    feature = "tokio-postgres",
    feature = "hyperdrive"
))]
pub(crate) mod named {
    use std::sync::LazyLock;

    use drizzle_postgres::values::PostgresValue;
    use smallvec::SmallVec;

    #[cfg(feature = "postgres-sync")]
    use super::postgres_sync_param_type as param_type;
    #[cfg(not(feature = "postgres-sync"))]
    use super::tokio_postgres_param_type as param_type;
    #[cfg(feature = "postgres-sync")]
    use postgres::types::{Kind, ToSql, Type};
    #[cfg(not(feature = "postgres-sync"))]
    use tokio_postgres::types::{Kind, ToSql, Type};

    /// Declared for a `NULL`. The server infers this type (OID 0) exactly as
    /// it does `UNKNOWN`; keeping them apart tells [`serves`] that the
    /// parameter fits a statement whatever type it has there.
    static NULL: LazyLock<Type> =
        LazyLock::new(|| Type::new("unspecified".into(), 0, Kind::Pseudo, "pg_catalog".into()));

    /// Each value's declared type, and the value to bind.
    ///
    /// The server infers the type of a `NULL`, an enum label and an array. In
    /// a statement that has one of those it also infers the type of text,
    /// whose bytes are the same for every text-like type.
    pub(crate) fn params<'p>(
        params: &[&'p PostgresValue<'_>],
    ) -> (SmallVec<[Type; 8]>, SmallVec<[&'p (dyn ToSql + Sync); 8]>) {
        let any_inferred = params.iter().any(|value| param_type(value).is_none());
        let types = params
            .iter()
            .map(|value| match value {
                PostgresValue::Null => NULL.clone(),
                PostgresValue::Text(_) if any_inferred => Type::UNKNOWN,
                value => param_type(value).unwrap_or(Type::UNKNOWN),
            })
            .collect();
        let values = params
            .iter()
            .map(|&value| value as &(dyn ToSql + Sync))
            .collect();
        (types, values)
    }

    /// Whether a statement prepared with the types `declared`, which the
    /// server resolved to `resolved`, runs the same SQL text with parameters
    /// of the types `wanted`.
    ///
    /// Without this, each combination of `NULL` and non-`NULL` columns in an
    /// insert would prepare and cache a statement of its own.
    pub(crate) fn serves(declared: &[Type], resolved: &[Type], wanted: &[Type]) -> bool {
        let inferred = |ty: &Type| *ty == *NULL || *ty == Type::UNKNOWN;
        declared.len() == wanted.len()
            && resolved.len() == wanted.len()
            && declared
                .iter()
                .zip(resolved)
                .zip(wanted)
                .all(|((declared, resolved), wanted)| {
                    *wanted == *NULL
                        || wanted == resolved
                        || (*wanted == Type::UNKNOWN && inferred(declared))
                })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_untyped_value_is_left_to_the_server() {
            let (types, _) = params(&[
                &PostgresValue::Null,
                &PostgresValue::Integer(1),
                &PostgresValue::Text("a".into()),
                &PostgresValue::Array(Vec::new()),
            ]);
            assert_eq!(
                types.as_slice(),
                [NULL.clone(), Type::INT4, Type::UNKNOWN, Type::UNKNOWN]
            );

            let (types, _) =
                params(&[&PostgresValue::Integer(1), &PostgresValue::Text("a".into())]);
            assert_eq!(types.as_slice(), [Type::INT4, Type::TEXT]);
        }

        #[test]
        fn a_statement_serves_any_null_pattern_but_no_other_type() {
            let resolved = [Type::INT8, Type::TEXT];
            let null = NULL.clone();

            assert!(serves(&resolved, &resolved, &[null.clone(), Type::TEXT]));
            assert!(serves(&[null.clone(), Type::UNKNOWN], &resolved, &resolved));
            assert!(serves(
                &[null.clone(), null.clone()],
                &resolved,
                &[Type::INT8, Type::UNKNOWN]
            ));

            // An `i32` sent to a `bigint` parameter would be misread.
            assert!(!serves(&resolved, &resolved, &[Type::INT4, Type::TEXT]));
            // An enum label cannot stand in for a declared `bigint`.
            assert!(!serves(&resolved, &resolved, &[Type::UNKNOWN, Type::TEXT]));
        }
    }
}
