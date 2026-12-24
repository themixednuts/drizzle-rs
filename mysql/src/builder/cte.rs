//! Common table expression (`WITH`) types for `MySQL` queries.
//!
//! Build a CTE with a SELECT builder's
//! [`into_cte`](crate::builder::QueryBuilder::into_cte), then pass it to
//! [`with`](crate::builder::QueryBuilder::with).
//!
//! # Examples
//!
//! ```rust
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
//!     .select((users.id, users.name))
//!     .from(users)
//!     .r#where(gt(users.id, 100_u64))
//!     .into_cte(Recent);
//! let (_, name) = recent.fields();
//!
//! let query = db.with(&recent).select(name).from(&recent);
//! assert_eq!(
//!     query.to_sql().sql(),
//!     "WITH `recent` AS (SELECT `users`.`id`, `users`.`name` FROM `users` WHERE `users`.`id` > ?) SELECT `recent`.`name` FROM `recent`"
//! );
//! ```

use crate::values::MySQLValue;

/// Something that can be listed in a `MySQL` `WITH` clause.
///
/// Implemented for every core [`CTEDefinition`](drizzle_core::cte::CTEDefinition)
/// over [`MySQLValue`].
pub trait CTEDefinition<'a>: drizzle_core::cte::CTEDefinition<'a, MySQLValue<'a>> {}

impl<'a, T> CTEDefinition<'a> for T where T: drizzle_core::cte::CTEDefinition<'a, MySQLValue<'a>> {}

/// A named `MySQL` CTE that can be read like a table.
///
/// See [`drizzle_core::cte::CTEView`].
pub type CTEView<'a, Name, Projection, Query> =
    drizzle_core::cte::CTEView<'a, MySQLValue<'a>, Name, Projection, Query>;
