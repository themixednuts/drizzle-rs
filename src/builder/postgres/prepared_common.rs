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
    use drizzle_postgres::values::wire::{Kind, ToSql, Type, array_type_of, type_of};
    use smallvec::SmallVec;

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
            other => type_of(other),
        }
        .unwrap_or_else(|| Type::new("unspecified".into(), 0, Kind::Pseudo, "pg_catalog".into()))
    }

    /// The array type of the first non-`NULL` element, looking through nested
    /// arrays, which share their element's array type. Text and enum labels
    /// are left to the server, since either may fill an enum array.
    fn array_type(elements: &[PostgresValue<'_>]) -> Option<Type> {
        match elements.iter().find(|element| !element.is_null())? {
            PostgresValue::Array(inner) => array_type(inner),
            element => array_type_of(&type_of(element)?),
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
    use drizzle_postgres::values::wire::{Kind, ToSql, Type, type_of};
    use smallvec::SmallVec;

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
        let any_inferred = params.iter().any(|value| type_of(value).is_none());
        let types = params
            .iter()
            .map(|value| match value {
                PostgresValue::Null => NULL.clone(),
                PostgresValue::Text(_) if any_inferred => Type::UNKNOWN,
                value => type_of(value).unwrap_or(Type::UNKNOWN),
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
