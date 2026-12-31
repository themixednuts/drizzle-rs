//! The Rust types a column's field can have without an attribute that names
//! its SQL type.

use std::ops::RangeInclusive;

use drizzle_types::mysql::MySQLType;
use drizzle_types::postgres::PostgreSQLType;
use drizzle_types::sqlite::SQLiteType;
use syn::{Expr, GenericArgument, PathArguments, PathSegment, Type};

/// A field type with an SQL type in at least one dialect.
///
/// It is recognized by its name, which may be qualified by any path, so a
/// type of the application cannot have one of these names.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RustType {
    Bool,
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    F32,
    F64,
    /// `rust_decimal::Decimal`.
    Decimal,
    String,
    /// `compact_str::CompactString`.
    CompactString,
    /// `arrayvec::ArrayString<N>`.
    ArrayString,
    /// `[char; N]`.
    CharArray,
    /// `Vec<u8>`.
    Blob,
    /// `bytes::Bytes` or `BytesMut`.
    Bytes,
    /// `smallvec::SmallVec<[u8; N]>`.
    SmallVec,
    /// `arrayvec::ArrayVec<u8, N>`.
    ArrayVec,
    /// `[u8; N]`.
    ByteArray,
    /// `uuid::Uuid`.
    Uuid,
    /// `serde_json::Value`, with its path: a bare `Value` can be anything.
    Json,
    /// The date of chrono, time or jiff.
    Date,
    /// Their time of day.
    Time,
    /// Their date and time without a time zone.
    DateTime,
    /// Their point in time.
    Timestamp,
    /// `std::net::IpAddr` or `cidr::IpInet`.
    IpAddr,
    /// `cidr::IpCidr`.
    IpCidr,
    /// The signed duration of chrono or time.
    Duration,
    /// `geo_types::Point`.
    Point,
    /// `geo_types::Rect`.
    Rect,
    /// `geo_types::LineString`.
    LineString,
    /// `bit_vec::BitVec`.
    BitVec,
    /// Any other type, which must implement the dialect's column trait.
    #[default]
    Other,
}

impl RustType {
    /// The type of a field, or of what is in its `Option`.
    #[must_use]
    pub fn of(ty: &Type) -> Self {
        let ty = option_inner(ty).unwrap_or(ty);
        match ty {
            Type::Array(array) if is_named(&array.elem, "u8") => return Self::ByteArray,
            Type::Array(array) if is_named(&array.elem, "char") => return Self::CharArray,
            Type::Group(group) => return Self::of(&group.elem),
            Type::Paren(paren) => return Self::of(&paren.elem),
            _ => {}
        }
        let Some(segment) = last_segment(ty) else {
            return Self::Other;
        };
        match segment.ident.to_string().as_str() {
            "bool" => Self::Bool,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "i64" => Self::I64,
            "isize" => Self::Isize,
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "u64" => Self::U64,
            "usize" => Self::Usize,
            "f32" => Self::F32,
            "f64" => Self::F64,
            "Decimal" => Self::Decimal,
            "String" => Self::String,
            "CompactString" => Self::CompactString,
            "ArrayString" => Self::ArrayString,
            "Vec" if type_argument(segment).is_some_and(|item| is_named(item, "u8")) => Self::Blob,
            "ArrayVec" if type_argument(segment).is_some_and(|item| is_named(item, "u8")) => {
                Self::ArrayVec
            }
            "SmallVec"
                if matches!(
                    type_argument(segment),
                    Some(Type::Array(array)) if is_named(&array.elem, "u8")
                ) =>
            {
                Self::SmallVec
            }
            "Bytes" | "BytesMut" => Self::Bytes,
            "Uuid" => Self::Uuid,
            "Value" if has_segment(ty, "serde_json") => Self::Json,
            "NaiveDate" | "Date" => Self::Date,
            "NaiveTime" | "Time" => Self::Time,
            // chrono's `DateTime` has a time zone parameter and jiff's has no
            // time zone.
            "DateTime" if !segment.arguments.is_empty() => Self::Timestamp,
            "NaiveDateTime" | "PrimitiveDateTime" | "DateTime" => Self::DateTime,
            "OffsetDateTime" | "Timestamp" => Self::Timestamp,
            "IpAddr" | "IpInet" => Self::IpAddr,
            "IpCidr" => Self::IpCidr,
            "Duration" if !has_segment(ty, "std") && !has_segment(ty, "core") => Self::Duration,
            "TimeDelta" => Self::Duration,
            "Point" => Self::Point,
            "Rect" => Self::Rect,
            "LineString" => Self::LineString,
            "BitVec" => Self::BitVec,
            _ => Self::Other,
        }
    }

    /// The type of a SQLite column. `None` if the type itself has to tell.
    #[must_use]
    pub const fn sqlite_type(self) -> Option<SQLiteType> {
        Some(match self {
            Self::Bool
            | Self::I8
            | Self::I16
            | Self::I32
            | Self::I64
            | Self::Isize
            | Self::U8
            | Self::U16
            | Self::U32
            | Self::Usize => SQLiteType::Integer,
            Self::F32 | Self::F64 => SQLiteType::Real,
            Self::String
            | Self::CompactString
            | Self::ArrayString
            | Self::Json
            | Self::Date
            | Self::Time
            | Self::DateTime
            | Self::Timestamp => SQLiteType::Text,
            Self::Blob
            | Self::Bytes
            | Self::SmallVec
            | Self::ArrayVec
            | Self::ByteArray
            | Self::Uuid => SQLiteType::Blob,
            _ => return None,
        })
    }

    /// The type of a PostgreSQL column. `None` if the type itself has to
    /// tell.
    #[must_use]
    pub const fn postgres_type(self) -> Option<PostgreSQLType> {
        Some(match self {
            Self::Bool => PostgreSQLType::Boolean,
            Self::I16 => PostgreSQLType::Smallint,
            Self::I32 => PostgreSQLType::Integer,
            Self::I64 => PostgreSQLType::Bigint,
            Self::F32 => PostgreSQLType::Real,
            Self::F64 => PostgreSQLType::DoublePrecision,
            Self::String => PostgreSQLType::Text,
            Self::CompactString | Self::ArrayString => PostgreSQLType::Varchar,
            Self::CharArray => PostgreSQLType::Char,
            Self::Blob | Self::Bytes | Self::SmallVec | Self::ArrayVec | Self::ByteArray => {
                PostgreSQLType::Bytea
            }
            Self::Uuid => PostgreSQLType::Uuid,
            Self::Json => PostgreSQLType::Jsonb,
            Self::Date => PostgreSQLType::Date,
            Self::Time => PostgreSQLType::Time,
            Self::DateTime => PostgreSQLType::Timestamp,
            Self::Timestamp => PostgreSQLType::Timestamptz,
            Self::IpAddr => PostgreSQLType::Inet,
            Self::IpCidr => PostgreSQLType::Cidr,
            Self::Duration => PostgreSQLType::Interval,
            Self::Point => PostgreSQLType::Point,
            Self::Rect => PostgreSQLType::Box,
            Self::LineString => PostgreSQLType::Path,
            Self::BitVec => PostgreSQLType::Varbit,
            Self::Decimal => PostgreSQLType::Numeric,
            _ => return None,
        })
    }

    /// The type of a MySQL column, without its length. `None` if the type
    /// itself has to tell.
    #[must_use]
    pub const fn mysql_type(self) -> Option<MySQLType> {
        Some(match self {
            Self::Bool => MySQLType::Boolean,
            Self::I8 => MySQLType::Tinyint,
            Self::I16 => MySQLType::Smallint,
            Self::I32 => MySQLType::Int,
            Self::I64 | Self::Isize => MySQLType::Bigint,
            Self::U8 => MySQLType::TinyintUnsigned,
            Self::U16 => MySQLType::SmallintUnsigned,
            Self::U32 => MySQLType::IntUnsigned,
            Self::U64 | Self::Usize => MySQLType::BigintUnsigned,
            Self::F32 => MySQLType::Float,
            Self::F64 => MySQLType::Double,
            Self::Decimal => MySQLType::Decimal,
            Self::String | Self::CompactString => MySQLType::Text,
            Self::ArrayString => MySQLType::Varchar,
            Self::CharArray => MySQLType::Char,
            Self::Blob | Self::Bytes | Self::SmallVec => MySQLType::Blob,
            Self::ArrayVec => MySQLType::Varbinary,
            Self::ByteArray | Self::Uuid => MySQLType::Binary,
            Self::Json => MySQLType::Json,
            Self::Date => MySQLType::Date,
            Self::Time => MySQLType::Time,
            Self::DateTime => MySQLType::Datetime,
            Self::Timestamp => MySQLType::Timestamp,
            _ => return None,
        })
    }

    /// The values of an integer type.
    pub(super) const fn integers(self) -> Option<RangeInclusive<i128>> {
        Some(match self {
            Self::I8 => i8::MIN as i128..=i8::MAX as i128,
            Self::I16 => i16::MIN as i128..=i16::MAX as i128,
            Self::I32 => i32::MIN as i128..=i32::MAX as i128,
            Self::I64 | Self::Isize => i64::MIN as i128..=i64::MAX as i128,
            Self::U8 => 0..=u8::MAX as i128,
            Self::U16 => 0..=u16::MAX as i128,
            Self::U32 => 0..=u32::MAX as i128,
            Self::U64 | Self::Usize => 0..=u64::MAX as i128,
            _ => return None,
        })
    }

    /// Whether the type is an integer, and then whether it is signed.
    #[must_use]
    pub const fn signedness(self) -> Option<bool> {
        match self {
            Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize => Some(true),
            Self::U8 | Self::U16 | Self::U32 | Self::U64 | Self::Usize => Some(false),
            _ => None,
        }
    }
}

/// `T` in `Option<T>`.
#[must_use]
pub fn option_inner(ty: &Type) -> Option<&Type> {
    inner(ty, "Option")
}

/// `T` in `Vec<T>`.
#[must_use]
pub fn vec_inner(ty: &Type) -> Option<&Type> {
    inner(ty, "Vec")
}

/// `N` in `[u8; N]`, `ArrayString<N>` or `ArrayVec<u8, N>`.
#[must_use]
pub fn capacity(ty: &Type) -> Option<Expr> {
    match ty {
        Type::Group(group) => return capacity(&group.elem),
        Type::Array(array) => return Some(ungrouped(array.len.clone())),
        _ => {}
    }
    let PathArguments::AngleBracketed(args) = &last_segment(ty)?.arguments else {
        return None;
    };
    match args.args.last()? {
        GenericArgument::Const(len) => Some(ungrouped(len.clone())),
        // A constant's name looks like a type's.
        GenericArgument::Type(Type::Path(path)) => Some(Expr::Path(syn::ExprPath {
            attrs: Vec::new(),
            qself: path.qself.clone(),
            path: path.path.clone(),
        })),
        _ => None,
    }
}

/// The expression in a fragment of a `macro_rules!`.
fn ungrouped(expr: Expr) -> Expr {
    match expr {
        Expr::Group(group) => ungrouped(*group.expr),
        expr => expr,
    }
}

fn inner<'a>(ty: &'a Type, wrapper: &str) -> Option<&'a Type> {
    last_segment(ty)
        .filter(|segment| segment.ident == wrapper)
        .and_then(type_argument)
}

fn last_segment(ty: &Type) -> Option<&PathSegment> {
    match ty {
        Type::Path(path) => path.path.segments.last(),
        Type::Group(group) => last_segment(&group.elem),
        _ => None,
    }
}

/// The segment's first type argument.
fn type_argument(segment: &PathSegment) -> Option<&Type> {
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

fn is_named(ty: &Type, name: &str) -> bool {
    last_segment(ty).is_some_and(|segment| segment.ident == name)
}

fn has_segment(ty: &Type, name: &str) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.iter().any(|segment| segment.ident == name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn recognizes_types_by_their_last_name() {
        let cases: [(Type, RustType); 14] = [
            (parse_quote!(Option<i64>), RustType::I64),
            (parse_quote!(std::string::String), RustType::String),
            (parse_quote!(Vec<u8>), RustType::Blob),
            (parse_quote!(Vec<String>), RustType::Other),
            (parse_quote!([u8; 16]), RustType::ByteArray),
            (parse_quote!(SmallVec<[u8; 16]>), RustType::SmallVec),
            (parse_quote!(arrayvec::ArrayVec<u8, 4>), RustType::ArrayVec),
            (parse_quote!(serde_json::Value), RustType::Json),
            (parse_quote!(Value), RustType::Other),
            (parse_quote!(chrono::DateTime<Utc>), RustType::Timestamp),
            (parse_quote!(jiff::civil::DateTime), RustType::DateTime),
            (parse_quote!(time::Date), RustType::Date),
            (parse_quote!(MyString), RustType::Other),
            (parse_quote!(&str), RustType::Other),
        ];
        for (ty, expected) in cases {
            assert_eq!(RustType::of(&ty), expected, "{ty:?}");
        }
    }

    #[test]
    fn reads_capacities() {
        let capacity = |ty: Type| capacity(&ty);
        assert_eq!(capacity(parse_quote!([u8; 4])), Some(parse_quote!(4)));
        assert_eq!(
            capacity(parse_quote!(ArrayString<8>)),
            Some(parse_quote!(8))
        );
        assert_eq!(
            capacity(parse_quote!(ArrayVec<u8, LEN>)),
            Some(parse_quote!(LEN))
        );
        assert_eq!(capacity(parse_quote!(String)), None);
    }
}
