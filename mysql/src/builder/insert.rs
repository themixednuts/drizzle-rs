//! `INSERT` builder states and clause methods. See [`InsertBuilder`].

use crate::common::MySQLSchemaType;
use crate::traits::MySQLTable;
use crate::values::MySQLValue;
use drizzle_core::{SQL, SQLChunk, ToSQL, Token};

pub use drizzle_core::builder::{
    InsertColumnsSet, InsertIgnoreSet, InsertInitial, InsertValuesSet,
};

/// Builder state after
/// [`on_duplicate_key_update`](InsertBuilder::on_duplicate_key_update).
#[derive(Debug, Clone, Copy, Default)]
pub struct InsertOnDuplicateKeyUpdateSet;

impl drizzle_core::ExecutableState for InsertOnDuplicateKeyUpdateSet {
    type Rows<R: drizzle_core::row::RowCount> = drizzle_core::row::ZeroOrMore;
}

/// An `INSERT` query being built for `MySQL`.
///
/// This is [`QueryBuilder`](super::QueryBuilder) in one of the `Insert*`
/// states. Start it with [`QueryBuilder::insert`](super::QueryBuilder::insert).
///
/// # Clause order
///
/// 1. Optionally [`ignore`](Self::ignore), for `INSERT IGNORE`.
/// 2. A row source: [`values`](Self::values) or [`value`](Self::value),
///    [`select`](Self::select), or [`columns`](Self::columns) followed by
///    `select`.
/// 3. Optionally [`on_duplicate_key_update`](Self::on_duplicate_key_update).
///
/// `MySQL` has no `RETURNING`; the driver reports the affected row count
/// and last insert id instead. [`prepare`](Self::prepare) is available once
/// the rows are given.
///
/// # Examples
///
/// ```rust
#[doc = include_str!("../doctest_setup.txt")]
/// let query = db
///     .insert(users)
///     .value(InsertUsers::new("Alice"))
///     .on_duplicate_key_update(UpdateUsers::default().with_name("Alice"));
/// assert_eq!(
///     query.to_sql().sql(),
///     "INSERT INTO `users` (`name`) VALUES (?) ON DUPLICATE KEY UPDATE `name` = ?"
/// );
/// ```
pub type InsertBuilder<'a, Schema, State, Table, Marker = (), Row = ()> =
    super::QueryBuilder<'a, Schema, State, Table, Marker, Row>;

drizzle_core::builder_methods! {
    (InsertBuilder query ['a] 'a MySQLValue<'a>; MySQLSchemaType)
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(users)
    ///     .values([InsertUsers::new("Alice"), InsertUsers::new("Bob")]);
    /// assert_eq!(query.to_sql().sql(), "INSERT INTO `users` (`name`) VALUES (?), (?)");
    /// ```
    insert_rows;
    insert_ignore_rows;
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db
    ///     .insert(posts)
    ///     .columns((posts.user_id, posts.title))
    ///     .select(db.select((users.id, users.name)).from(users));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     "INSERT INTO `posts` (`user_id`, `title`) SELECT `users`.`id`, `users`.`name` FROM `users`"
    /// );
    /// ```
    insert_columns_rows;
}

impl<'a, S, T> InsertBuilder<'a, S, InsertInitial, T> {
    /// Turns this statement into `INSERT IGNORE`.
    ///
    /// `MySQL` then skips rows that duplicate a key, and also turns many other
    /// errors (such as out-of-range values) into warnings. Use it only when
    /// that is what you want; for duplicates alone, prefer
    /// [`on_duplicate_key_update`](Self::on_duplicate_key_update).
    ///
    /// # Examples
    ///
    /// ```rust
    #[doc = include_str!("../doctest_setup.txt")]
    /// let query = db.insert(users).ignore().value(InsertUsers::new("Alice"));
    /// assert_eq!(query.to_sql().sql(), "INSERT IGNORE INTO `users` (`name`) VALUES (?)");
    /// ```
    #[must_use]
    pub fn ignore(mut self) -> InsertBuilder<'a, S, InsertIgnoreSet, T> {
        debug_assert!(matches!(
            self.sql.chunks.first(),
            Some(SQLChunk::Token(Token::INSERT))
        ));
        self.sql.chunks.insert(1, SQLChunk::Token(Token::IGNORE));
        InsertBuilder::from_sql(self.sql)
    }
}

impl<'a, S, T: MySQLTable<'a>> InsertBuilder<'a, S, InsertValuesSet, T> {
    /// Adds `ON DUPLICATE KEY UPDATE`, which updates the existing row when the
    /// new one would duplicate any primary or unique key.
    ///
    /// `values` is the table's `Update*` model. `MySQL` picks the conflicting
    /// key itself, so there is no conflict target.
    pub fn on_duplicate_key_update(
        self,
        values: T::Update,
    ) -> InsertBuilder<'a, S, InsertOnDuplicateKeyUpdateSet, T> {
        let update = SQL::from_iter([Token::ON, Token::DUPLICATE, Token::KEY, Token::UPDATE]);
        InsertBuilder::from_sql(self.sql.append(update).append(values.into_sql()))
    }
}

mutation_builder_methods!(
    InsertBuilder,
    order_by: [] => InsertValuesSet,
    limit: [] => InsertValuesSet,
);
