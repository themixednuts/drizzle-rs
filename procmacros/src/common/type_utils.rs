//! Shared helpers for inspecting `syn::Type` without stringification.

use syn::{GenericArgument, Path, PathArguments, Type};

fn last_path_ident(path: &Path) -> Option<&syn::Ident> {
    path.segments.last().map(|seg| &seg.ident)
}

fn path_contains_ident(path: &Path, ident: &str) -> bool {
    path.segments.iter().any(|seg| seg.ident == ident)
}

const fn type_path(ty: &Type) -> Option<&Path> {
    if let Type::Path(type_path) = ty {
        Some(&type_path.path)
    } else {
        None
    }
}

pub fn is_option_type(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|ident| ident == "Option")
}

pub fn option_inner_type(ty: &Type) -> Option<&Type> {
    let path = type_path(ty)?;
    let segment = path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| {
        if let GenericArgument::Type(inner) = arg {
            Some(inner)
        } else {
            None
        }
    })
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn unwrap_option(ty: &Type) -> &Type {
    option_inner_type(ty).unwrap_or(ty)
}

pub fn type_is_int(ty: &Type, ident: &str) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == ident)
}

pub fn type_is_bool(ty: &Type) -> bool {
    type_is_int(ty, "bool")
}

pub fn type_is_float(ty: &Type, ident: &str) -> bool {
    type_is_int(ty, ident)
}

pub fn type_is_string_like(ty: &Type) -> bool {
    if type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "String")
    {
        return true;
    }
    if let Type::Reference(reference) = ty
        && let Type::Path(path) = reference.elem.as_ref()
    {
        return path
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "str");
    }
    false
}

pub fn type_is_vec_u8(ty: &Type) -> bool {
    vec_inner_type(ty).is_some_and(|inner| {
        matches!(
            inner,
            Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "u8")
        )
    })
}

pub fn vec_inner_type(ty: &Type) -> Option<&Type> {
    let path = type_path(ty)?;
    let segment = path.segments.last()?;
    if segment.ident != "Vec" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| {
        if let GenericArgument::Type(inner) = arg {
            Some(inner)
        } else {
            None
        }
    })
}

#[cfg(feature = "sqlite")]
pub fn type_is_byte_slice(ty: &Type) -> bool {
    match ty {
        Type::Reference(reference) => match reference.elem.as_ref() {
            Type::Slice(slice) => matches!(
                slice.elem.as_ref(),
                Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "u8")
            ),
            _ => false,
        },
        Type::Slice(slice) => matches!(
            slice.elem.as_ref(),
            Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "u8")
        ),
        _ => false,
    }
}

pub fn type_is_array_u8(ty: &Type) -> bool {
    match ty {
        Type::Array(array) => matches!(
            array.elem.as_ref(),
            Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "u8")
        ),
        _ => false,
    }
}

#[cfg(any(feature = "postgres", feature = "mysql"))]
pub fn type_is_array_char(ty: &Type) -> bool {
    match ty {
        Type::Array(array) => matches!(
            array.elem.as_ref(),
            Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "char")
        ),
        _ => false,
    }
}

pub fn type_is_array_string(ty: &Type) -> bool {
    type_path(ty)
        .and_then(|path| path.segments.last())
        .is_some_and(|seg| {
            seg.ident == "ArrayString"
                || (cfg!(feature = "compact-str") && seg.ident == "CompactString")
        })
}

#[cfg(feature = "smallvec")]
fn type_is_smallvec_u8(ty: &Type) -> bool {
    let Some(path) = type_path(ty) else {
        return false;
    };
    let Some(segment) = path.segments.last() else {
        return false;
    };
    if segment.ident != "SmallVec" {
        return false;
    }

    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return false;
    };

    args.args.iter().any(|arg| {
        if let GenericArgument::Type(Type::Array(array)) = arg {
            matches!(
                array.elem.as_ref(),
                Type::Path(path) if path.path.segments.last().is_some_and(|seg| seg.ident == "u8")
            )
        } else {
            false
        }
    })
}

#[cfg(feature = "bytes")]
fn type_is_bytes_type(ty: &Type) -> bool {
    let Some(path) = type_path(ty) else {
        return false;
    };

    let Some(last) = path.segments.last() else {
        return false;
    };

    // Accept both fully-qualified (`bytes::Bytes`) and imported (`Bytes`) names.
    // This may match user-defined aliases with the same identifier.
    last.ident == "Bytes" || last.ident == "BytesMut"
}

pub fn type_is_arrayvec_u8(ty: &Type) -> bool {
    #[cfg(feature = "bytes")]
    if type_is_bytes_type(ty) {
        return true;
    }

    #[cfg(feature = "smallvec")]
    if type_is_smallvec_u8(ty) {
        return true;
    }

    let Some(path) = type_path(ty) else {
        return false;
    };
    let Some(segment) = path.segments.last() else {
        return false;
    };
    if segment.ident != "ArrayVec" {
        return false;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return false;
    };
    args.args.iter().any(|arg| {
        if let GenericArgument::Type(Type::Path(inner)) = arg {
            inner
                .path
                .segments
                .last()
                .is_some_and(|seg| seg.ident == "u8")
        } else {
            false
        }
    })
}

pub fn type_is_uuid(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "Uuid")
}

pub fn type_is_json_value(ty: &Type) -> bool {
    let Some(path) = type_path(ty) else {
        return false;
    };
    let Some(last) = last_path_ident(path) else {
        return false;
    };
    if last != "Value" {
        return false;
    }
    // Only match serde_json::Value (qualified path), not bare `Value` which
    // could be any user-defined type
    path_contains_ident(path, "serde_json")
}

pub fn type_is_naive_date(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "NaiveDate")
}

pub fn type_is_naive_time(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "NaiveTime")
}

pub fn type_is_naive_datetime(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "NaiveDateTime")
}

/// chrono's `DateTime<Tz>`. jiff's `civil::DateTime` takes no type parameter
/// and has no time zone (see [`type_is_primitive_date_time`]).
pub fn type_is_datetime_tz(ty: &Type) -> bool {
    type_path(ty)
        .and_then(|path| path.segments.last())
        .is_some_and(|segment| segment.ident == "DateTime" && !segment.arguments.is_empty())
}

/// `time::Date` or `jiff::civil::Date`.
pub fn type_is_time_date(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "Date")
}

/// `time::Time` or `jiff::civil::Time`.
pub fn type_is_time_time(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "Time")
}

/// A date and time without a time zone: `time::PrimitiveDateTime`, or
/// jiff's `civil::DateTime` (which, unlike chrono's, takes no type parameter).
pub fn type_is_primitive_date_time(ty: &Type) -> bool {
    type_path(ty)
        .and_then(|path| path.segments.last())
        .is_some_and(|segment| {
            segment.ident == "PrimitiveDateTime"
                || (segment.ident == "DateTime" && segment.arguments.is_empty())
        })
}

/// An instant: `time::OffsetDateTime` or `jiff::Timestamp`.
pub fn type_is_offset_datetime(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "OffsetDateTime" || id == "Timestamp")
}

#[cfg(feature = "postgres")]
pub fn type_is_ip_addr(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "IpAddr" || id == "IpInet")
}

#[cfg(feature = "postgres")]
pub fn type_is_ip_cidr(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "IpCidr")
}

#[cfg(feature = "postgres")]
pub fn type_is_mac_addr(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "MacAddress")
}

#[cfg(feature = "postgres")]
pub fn type_is_geo_point(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "Point")
}

#[cfg(feature = "postgres")]
pub fn type_is_geo_rect(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "Rect")
}

#[cfg(feature = "postgres")]
pub fn type_is_geo_linestring(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "LineString")
}

#[cfg(feature = "postgres")]
pub fn type_is_bit_vec(ty: &Type) -> bool {
    type_path(ty)
        .and_then(last_path_ident)
        .is_some_and(|id| id == "BitVec")
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn test_is_option_type() {
        let option_type: Type = parse_quote!(Option<String>);
        assert!(is_option_type(&option_type));

        let non_option: Type = parse_quote!(String);
        assert!(!is_option_type(&non_option));

        let nested_option: Type = parse_quote!(Option<Option<i32>>);
        assert!(is_option_type(&nested_option));
    }

    #[test]
    fn test_option_inner_type() {
        let option_type: Type = parse_quote!(Option<String>);
        assert_eq!(option_inner_type(&option_type), Some(&parse_quote!(String)));

        let non_option: Type = parse_quote!(String);
        assert_eq!(option_inner_type(&non_option), None);
    }
}
