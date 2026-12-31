//! Values read from the text `PostgreSQL` prints for them.
//!
//! Drivers that bind and decode binary values (`postgres`, `tokio-postgres`)
//! do not use this. A relational query's JSON holds this text, and the AWS
//! Data API returns it.

use crate::prelude::*;
use drizzle_core::error::DrizzleError;

/// A type read from the text `PostgreSQL` prints for it.
///
/// Used by generated relational query decoders and the AWS Data API row
/// decoders; not meant to be implemented outside drizzle.
#[doc(hidden)]
pub trait FromPostgresText: Sized {
    /// Reads `Self` from `text`.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when `text` is not a value
    /// of the type's `PostgreSQL` text form, or is outside the range `Self`
    /// can hold.
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError>;
}

/// A column that relational queries read from the text inside their JSON: a
/// [`FromPostgresText`] value or an array of them.
#[cfg(feature = "query")]
#[doc(hidden)]
pub trait FromProjectedText: Sized {
    /// Decodes a field that is not NULL.
    ///
    /// # Errors
    ///
    /// Returns [`DrizzleError::ConversionError`] when the JSON is not a string
    /// (or an array of strings), or a string is not a value of the type.
    fn from_projected_text(projected: &serde_json::Value) -> Result<Self, DrizzleError>;
}

#[cfg(feature = "query")]
impl<T: FromPostgresText> FromProjectedText for T {
    fn from_projected_text(projected: &serde_json::Value) -> Result<Self, DrizzleError> {
        let text = projected.as_str().ok_or_else(|| {
            DrizzleError::ConversionError(format!("expected a JSON string, got {projected}").into())
        })?;
        T::from_postgres_text(text)
    }
}

#[cfg(feature = "query")]
fn elements(projected: &serde_json::Value) -> Result<&[serde_json::Value], DrizzleError> {
    projected.as_array().map(Vec::as_slice).ok_or_else(|| {
        DrizzleError::ConversionError(format!("expected a JSON array, got {projected}").into())
    })
}

#[cfg(feature = "query")]
impl<T: FromPostgresText> FromProjectedText for Vec<T> {
    fn from_projected_text(projected: &serde_json::Value) -> Result<Self, DrizzleError> {
        elements(projected)?
            .iter()
            .map(T::from_projected_text)
            .collect()
    }
}

#[cfg(feature = "query")]
impl<T: FromPostgresText> FromProjectedText for Vec<Option<T>> {
    fn from_projected_text(projected: &serde_json::Value) -> Result<Self, DrizzleError> {
        elements(projected)?
            .iter()
            .map(|element| match element {
                serde_json::Value::Null => Ok(None),
                element => T::from_projected_text(element).map(Some),
            })
            .collect()
    }
}

macro_rules! from_str {
    ($($ty:ty),+) => {$(
        impl FromPostgresText for $ty {
            fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
                text.parse().map_err(|error| {
                    DrizzleError::ConversionError(
                        format!("{text:?} is no {}: {error}", stringify!($ty)).into(),
                    )
                })
            }
        }
    )+};
}

// `NaN`, `Infinity` and `-Infinity` too.
from_str!(f32, f64);

#[cfg(feature = "uuid")]
from_str!(uuid::Uuid);

#[cfg(feature = "rust-decimal")]
from_str!(rust_decimal::Decimal);

#[cfg(feature = "cidr")]
from_str!(cidr::IpInet, cidr::IpCidr);

#[cfg(feature = "cidr")]
impl FromPostgresText for core::net::IpAddr {
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
        cidr::IpInet::from_postgres_text(text).and_then(super::host)
    }
}

#[cfg(feature = "bit-vec")]
impl FromPostgresText for bit_vec::BitVec {
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
        text.chars()
            .map(|digit| match digit {
                '0' => Ok(false),
                '1' => Ok(true),
                _ => Err(DrizzleError::ConversionError(
                    format!("{text:?} is no bit string").into(),
                )),
            })
            .collect()
    }
}

/// The points in the text of a geometric value: `(1,2)`, `(3,4),(1,2)`,
/// `[(1,2),(3,4)]` or `((1,2),(3,4))`.
#[cfg(feature = "geo-types")]
fn points(text: &str) -> Result<Vec<geo_types::Coord<f64>>, DrizzleError> {
    let not_a_shape =
        || DrizzleError::ConversionError(format!("{text:?} is no list of points").into());
    let numbers = text
        .split(['(', ')', '[', ']', ','])
        .map(str::trim)
        .filter(|number| !number.is_empty())
        .map(|number| number.parse::<f64>().map_err(|_| not_a_shape()))
        .collect::<Result<Vec<_>, _>>()?;
    let (pairs, rest) = numbers.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(not_a_shape());
    }
    Ok(pairs.iter().map(|&[x, y]| (x, y).into()).collect())
}

/// Exactly `N` points.
#[cfg(feature = "geo-types")]
fn exact_points<const N: usize>(text: &str) -> Result<[geo_types::Coord<f64>; N], DrizzleError> {
    points(text)?.try_into().map_err(|found: Vec<_>| {
        DrizzleError::ConversionError(
            format!("expected {N} points, got {} in {text:?}", found.len()).into(),
        )
    })
}

#[cfg(feature = "geo-types")]
impl FromPostgresText for geo_types::Point<f64> {
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
        exact_points(text).map(|[point]| point.into())
    }
}

#[cfg(feature = "geo-types")]
impl FromPostgresText for geo_types::Rect<f64> {
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
        exact_points(text).map(|[one, other]| Self::new(one, other))
    }
}

#[cfg(feature = "geo-types")]
impl FromPostgresText for geo_types::LineString<f64> {
    fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
        points(text).map(Self::new)
    }
}
