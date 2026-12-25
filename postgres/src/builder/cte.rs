//! Common table expression (`WITH`) types for `PostgreSQL` queries.
//!
//! Build a CTE with a SELECT builder's
//! [`into_cte`](crate::builder::QueryBuilder::into_cte), then pass it to
//! [`with`](crate::builder::QueryBuilder::with).
//!
//! # Examples
//!
//! ```rust
#![doc = include_str!("../doctest_crate.txt")]
#![doc = include_str!("../doctest_setup.txt")]
//! use drizzle::core::expr::gt;
//!
//! #[derive(Clone, Copy)]
//! struct Recent;
//! impl drizzle::core::Tag for Recent {
//!     const NAME: &'static str = "recent";
//! }
//!
//! let recent = db
//!     .select((user.id, user.name))
//!     .from(user)
//!     .r#where(gt(user.id, 100))
//!     .into_cte(Recent);
//! let (_, name) = recent.fields();
//!
//! let query = db.with(&recent).select(name).from(&recent);
//! assert_eq!(
//!     query.to_sql().sql(),
//!     r#"WITH "recent" AS (SELECT "users"."id", "users"."name" FROM "users" WHERE "users"."id" > $1) SELECT "recent"."name" FROM "recent""#
//! );
//! # }
//! ```

use crate::values::PostgresValue;

/// Something that can be listed in a `PostgreSQL` `WITH` clause.
///
/// Implemented for every core [`CTEDefinition`](drizzle_core::cte::CTEDefinition)
/// over [`PostgresValue`].
pub trait CTEDefinition<'a>: drizzle_core::cte::CTEDefinition<'a, PostgresValue<'a>> {}

impl<'a, T> CTEDefinition<'a> for T where T: drizzle_core::cte::CTEDefinition<'a, PostgresValue<'a>> {}

/// A named `PostgreSQL` CTE that can be read like a table.
///
/// See [`drizzle_core::cte::CTEView`].
pub type CTEView<'a, Name, Projection, Query> =
    drizzle_core::cte::CTEView<'a, PostgresValue<'a>, Name, Projection, Query>;
