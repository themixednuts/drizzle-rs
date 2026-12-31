//! What a field's Rust type says about its column.

use drizzle_migrations::attributes::RustType;
use syn::Type;

/// The type of a field, if drizzle was built to convert it. Without the
/// feature a type of that name is the user's own.
pub fn rust_type(ty: &Type) -> RustType {
    let rust_type = RustType::of(ty);
    // Without the features the arms are all the same.
    #[allow(clippy::match_like_matches_macro)]
    let is_enabled = match rust_type {
        RustType::Decimal => cfg!(feature = "rust-decimal"),
        RustType::CompactString => cfg!(feature = "compact-str"),
        RustType::Bytes => cfg!(feature = "bytes"),
        RustType::SmallVec => cfg!(feature = "smallvec"),
        RustType::Uuid => cfg!(feature = "uuid"),
        RustType::Duration => cfg!(any(feature = "chrono", feature = "time")),
        RustType::IpAddr | RustType::IpCidr => cfg!(feature = "cidr"),
        RustType::Point | RustType::Rect | RustType::LineString => cfg!(feature = "geo-types"),
        RustType::BitVec => cfg!(feature = "bit-vec"),
        _ => true,
    };
    if is_enabled {
        rust_type
    } else {
        RustType::Other
    }
}
