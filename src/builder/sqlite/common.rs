//! The SQLite database handle, and the query builder attached to a handle or
//! transaction. See [`attached`](crate::builder::attached).

#![allow(clippy::type_complexity)]

use core::marker::PhantomData;

use crate::builder::attached::{attached_builder, attached_on_conflict, start_methods};
use drizzle_core::builder::{
    InsertDoUpdateSet, InsertOnConflictSet, InsertValuesSet, IntoSelectQuery,
};
use drizzle_core::{ConflictTarget, ToSQL};
use drizzle_sqlite::builder::{
    OnConflictBuilder, insert::SQLiteOnConflictOutput, select::SelectBuilder,
};
use drizzle_sqlite::common::SQLiteSchemaType;
use drizzle_sqlite::values::SQLiteValue;

attached_builder! {
    /// A query being built against a SQLite [`Drizzle`] handle or transaction.
    ///
    /// Start one with [`Drizzle::select`], [`insert`](Drizzle::insert),
    /// [`update`](Drizzle::update), or [`delete`](Drizzle::delete), chain
    /// clauses, then run it with the driver's `.execute()`, `.all()`, `.get()`,
    /// or `.rows()`. Each clause method is only available where it is valid SQL
    /// (for example, `.having()` only after `.group_by()`). The builder
    /// implements `ToSQL`, so `.to_sql().sql()` shows the SQL it will run.
    SQLiteValue
}

drizzle_core::state_traits!(in drizzle_sqlite::builder::select;);

drizzle_core::builder_methods! {
    (Attached attached ['db, 'q, Runner] 'q SQLiteValue<'q>; SQLiteSchemaType)
    start;
    start_insert;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.select(users.name).from(users).comment("report");
    /// assert_eq!(query.to_sql().sql(), r#"/*report*/ SELECT "users"."name" FROM "users""#);
    /// # Ok(())
    /// # }
    /// ```
    comments;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// // A table handle, a table alias, a CTE, or a derived table (`.alias(..)`).
    /// let query = db.select(users.name).from(users);
    /// assert_eq!(query.to_sql().sql(), r#"SELECT "users"."name" FROM "users""#);
    /// # Ok(())
    /// # }
    /// ```
    from;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// // Pass a table to join on its foreign key ...
    /// let query = db.select((users.name, posts.title)).from(users).join(posts);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name", "posts"."title" FROM "users" JOIN "posts" ON "posts"."author_id" = "users"."id""#,
    /// );
    ///
    /// // ... or a `(table, condition)` pair for your own ON condition.
    /// let rows: Vec<(String, String)> = db
    ///     .select((users.name, posts.title))
    ///     .from(users)
    ///     .join((posts, eq(users.id, posts.author_id)))
    ///     .all()?;
    /// assert_eq!(rows.len(), 2);
    ///
    /// let query = db.select((users.name, posts.title)).from(users).cross_join(posts);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name", "posts"."title" FROM "users" CROSS JOIN "posts""#,
    /// );
    /// # Ok(())
    /// # }
    /// ```
    joins;
    full_joins;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::{eq, gt};
    ///
    /// // A tuple of conditions means AND.
    /// let query = db.select(users.id).from(users).r#where((gt(users.age, 18), eq(users.name, "Alice")));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."id" FROM "users" WHERE ("users"."age" > ? AND "users"."name" = ?)"#,
    /// );
    /// let ids: Vec<i64> = query.all()?;
    /// # Ok(())
    /// # }
    /// ```
    r#where;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::count;
    ///
    /// let per_author: Vec<(i64, i64)> = db
    ///     .select((posts.author_id, count(posts.id)))
    ///     .from(posts)
    ///     .group_by(posts.author_id)
    ///     .all()?;
    /// assert_eq!(per_author, vec![(1, 2)]);
    /// # Ok(())
    /// # }
    /// ```
    group_by;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::{count, gt};
    ///
    /// let prolific: Vec<i64> = db
    ///     .select(posts.author_id)
    ///     .from(posts)
    ///     .group_by(posts.author_id)
    ///     .having(gt(count(posts.id), 1))
    ///     .all()?;
    /// assert_eq!(prolific, vec![1]);
    /// # Ok(())
    /// # }
    /// ```
    having;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::{asc, desc};
    ///
    /// let query = db.select(users.name).from(users).order_by((desc(users.age), asc(users.name)));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"SELECT "users"."name" FROM "users" ORDER BY "users"."age" DESC, "users"."name" ASC"#,
    /// );
    /// # Ok(())
    /// # }
    /// ```
    order_by;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.select(users.name).from(users).limit(2);
    /// assert_eq!(query.to_sql().sql(), r#"SELECT "users"."name" FROM "users" LIMIT 2"#);
    /// assert_eq!(query.all::<String, _>()?.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    limit;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.select(users.name).from(users).limit(10).offset(1);
    /// assert_eq!(query.to_sql().sql(), r#"SELECT "users"."name" FROM "users" LIMIT 10 OFFSET 1"#);
    /// # Ok(())
    /// # }
    /// ```
    offset;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::{gte, lte};
    ///
    /// let query = db
    ///     .select(users.name)
    ///     .from(users)
    ///     .r#where(lte(users.age, 18))
    ///     .union(db.select(users.name).from(users).r#where(gte(users.age, 30)));
    /// let names: Vec<String> = query.all()?;
    /// assert_eq!(names.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    set_operations;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::eq;
    /// use drizzle::sqlite::prelude::tag;
    ///
    /// tag!(Recent, "recent");
    ///
    /// // A subquery in FROM/JOIN position, with typed output columns.
    /// let recent = db.select((posts.author_id, posts.title)).from(posts).alias(Recent);
    /// let (author_id, title) = recent.fields();
    ///
    /// let rows: Vec<(String, String)> = db
    ///     .select((users.name, title))
    ///     .from(users)
    ///     .join((recent, eq(users.id, author_id)))
    ///     .all()?;
    /// assert_eq!(rows.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    alias;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.insert(users).value(InsertUsers::new("Dana", 41).with_email("dana@example.com"));
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name", "email", "age") VALUES (?, ?, ?)"#,
    /// );
    /// query.execute()?;
    ///
    /// db.insert(users)
    ///     .values([InsertUsers::new("Dana", 41), InsertUsers::new("Eli", 19)])
    ///     .execute()?;
    /// # Ok(())
    /// # }
    /// ```
    insert_rows;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// // Copy every user into the same table (new ids are generated).
    /// let source = db.select((users.name, users.email, users.age)).from(users);
    /// db.insert(users)
    ///     .columns((users.name, users.email, users.age))
    ///     .select(source)
    ///     .execute()?;
    /// # Ok(())
    /// # }
    /// ```
    insert_columns_rows;
    upsert_where;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// db.update(users)
    ///     .set(UpdateUsers::default().with_age(27).with_email("alex@new.example"))
    ///     .r#where(eq(users.id, 1))
    ///     .execute()?;
    /// # Ok(())
    /// # }
    /// ```
    update_set;
    update_where;
    delete_where;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.insert(users).value(InsertUsers::new("Dana", 41)).returning(users.id);
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("name", "age") VALUES (?, ?) RETURNING "users"."id""#,
    /// );
    /// let id: Option<i64> = query.get()?;
    /// assert_eq!(id, Some(4));
    ///
    /// use drizzle::core::expr::eq;
    ///
    /// let ages: Vec<i64> = db
    ///     .update(users)
    ///     .set(UpdateUsers::default().with_age(27))
    ///     .r#where(eq(users.id, 1))
    ///     .returning(users.age)
    ///     .all()?;
    /// assert_eq!(ages, vec![27]);
    ///
    ///
    /// let gone: Vec<String> = db
    ///     .delete(comments)
    ///     .r#where(eq(comments.id, 1))
    ///     .returning(comments.body)
    ///     .all()?;
    /// assert_eq!(gone, vec!["Nice post".to_string()]);
    /// # Ok(())
    /// # }
    /// ```
    returning;
}

attached_on_conflict! {
    SQLiteValue, SQLiteSchemaType, SQLiteOnConflictOutput;
    on_conflict;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db.insert(users).value(InsertUsers::new("Alex Smith", 26).with_id(1)).on_conflict_do_nothing();
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("id", "name", "age") VALUES (?, ?, ?) ON CONFLICT DO NOTHING"#,
    /// );
    /// assert_eq!(query.execute()?, 0);
    /// # Ok(())
    /// # }
    /// ```
    on_conflict_do_nothing;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// let query = db
    ///     .insert(users)
    ///     .value(InsertUsers::new("Alex Smith", 26).with_id(1))
    ///     .on_conflict(users.id)
    ///     .do_nothing();
    /// assert_eq!(
    ///     query.to_sql().sql(),
    ///     r#"INSERT INTO "users" ("id", "name", "age") VALUES (?, ?, ?) ON CONFLICT ("id") DO NOTHING"#,
    /// );
    /// query.execute()?;
    /// # Ok(())
    /// # }
    /// ```
    do_nothing;
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// // Upsert: insert user 1, or bump the age when the id already exists.
    /// db.insert(users)
    ///     .value(InsertUsers::new("Alex Smith", 27).with_id(1))
    ///     .on_conflict(users.id)
    ///     .do_update(UpdateUsers::default().with_age(27))
    ///     .execute()?;
    /// # Ok(())
    /// # }
    /// ```
    do_update;
}

/// Whether `sql` is a PRAGMA. Many return a row when they change a setting,
/// which the drivers' `execute` rejects after the change is made.
#[cfg(feature = "libsql")]
pub(crate) fn is_pragma(sql: &str) -> bool {
    sql.trim_start()
        .get(..6)
        .is_some_and(|keyword| keyword.eq_ignore_ascii_case("pragma"))
}

/// Defines the `pragma` method of a driver's handle or transaction, with the
/// `run` module of the place where it is called.
macro_rules! sqlite_pragma_method {
    (@define $(#[$doc:meta])* [$($async:ident)?] [$($await:tt)*] $bound:ident) => {
        $(#[$doc])*
        pub $($async)? fn pragma<P>(&self, pragma: P) -> drizzle_core::error::Result<P::Output>
        where
            P: drizzle_sqlite::pragma::$bound,
        {
            if let Some(setup) = pragma.setup_sql() {
                run::all(self, &drizzle_core::SQL::raw(setup), |_| Ok(()))$($await)*?;
            }
            let rows = run::all(self, &drizzle_core::SQL::raw(pragma.query_sql()), |row| {
                drizzle_sqlite::row::SQLiteRow::try_from(row).map_err(Into::into)
            })$($await)*?;
            pragma.decode(rows)
        }
    };
    (handle [$($async:ident)?] [$($await:tt)*]) => {
        crate::builder::sqlite::common::sqlite_pragma_method! { @define
            /// Runs a [`pragma`](crate::sqlite::pragma) and returns its typed
            /// result.
            ///
            /// Settings such as
            /// [`FOREIGN_KEYS`](crate::sqlite::pragma::FOREIGN_KEYS) are read
            /// with `.get()` and changed with `.set(value)`, which returns the
            /// value now in effect: SQLite reports no error for a change it
            /// does not make. They apply to this connection only, unless SQLite
            /// stores them in the file.
            ///
            /// # Examples
            ///
            /// ```
            /// # #[cfg(feature = "rusqlite")]
            /// # fn main() -> drizzle::Result<()> {
            /// use drizzle::sqlite::pragma::{self, Synchronous};
            /// use drizzle::sqlite::rusqlite::Drizzle;
            /// use std::time::Duration;
            ///
            /// let (db, ()) = Drizzle::new(rusqlite::Connection::open_in_memory()?);
            ///
            /// assert!(db.pragma(pragma::FOREIGN_KEYS.set(true))?);
            /// db.pragma(pragma::BUSY_TIMEOUT.set(Duration::from_secs(5)))?;
            /// assert_eq!(db.pragma(pragma::SYNCHRONOUS.get())?, Synchronous::Full);
            ///
            /// db.execute(drizzle::sql!("CREATE TABLE notes (body TEXT NOT NULL)"))?;
            /// let columns = db.pragma(pragma::table_info("notes"))?;
            /// assert_eq!(columns[0].name, "body");
            /// assert!(columns[0].not_null);
            /// # Ok(())
            /// # }
            /// # #[cfg(not(feature = "rusqlite"))]
            /// # fn main() {}
            /// ```
            ///
            /// # Errors
            ///
            /// Returns an error when SQLite rejects the PRAGMA or its result
            /// cannot be decoded, as when this SQLite build does not have it.
            [$($async)?] [$($await)*] PragmaStatement
        }
    };
    (transaction [$($async:ident)?] [$($await:tt)*]) => {
        crate::builder::sqlite::common::sqlite_pragma_method! { @define
            /// Runs a [`pragma`](crate::sqlite::pragma) inside the transaction
            /// and returns its typed result.
            ///
            /// SQLite ignores or rejects some settings inside a transaction,
            /// such as changing
            /// [`FOREIGN_KEYS`](crate::sqlite::pragma::FOREIGN_KEYS). Those do
            /// not compile here; set them on the database handle first. To
            /// postpone foreign key checks until commit, set
            /// [`DEFER_FOREIGN_KEYS`](crate::sqlite::pragma::DEFER_FOREIGN_KEYS).
            ///
            /// # Errors
            ///
            /// Returns an error when SQLite rejects the PRAGMA or its result
            /// cannot be decoded.
            [$($async)?] [$($await)*] TransactionPragma
        }
    };
}
pub(crate) use sqlite_pragma_method;

#[cfg(feature = "libsql")]
pub(crate) struct LibsqlCachedStatement {
    pub(crate) sql: Box<str>,
    pub(crate) statement: ::libsql::Statement,
}

#[cfg(feature = "libsql")]
pub(crate) struct LibsqlStatementCache(pub(crate) std::sync::Mutex<Option<LibsqlCachedStatement>>);

#[cfg(feature = "libsql")]
impl LibsqlStatementCache {
    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    /// Drops the cached statement.
    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap_or_else(|err| err.into_inner()) = None;
    }

    pub(crate) fn take(&self, sql: &str) -> Option<LibsqlCachedStatement> {
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if cache
            .as_ref()
            .is_some_and(|cached| cached.sql.as_ref() == sql)
        {
            cache.take()
        } else {
            None
        }
    }

    /// Keeps `cached` for reuse, reset first: a statement left mid-step
    /// (after `get()` read one row) holds the connection's read transaction
    /// open, which can serve later reads a stale snapshot and blocks WAL
    /// checkpoints until the statement is reused or evicted.
    pub(crate) fn store(&self, cached: LibsqlCachedStatement) {
        cached.statement.reset();
        let mut cache = self.0.lock().unwrap_or_else(|err| err.into_inner());
        *cache = Some(cached);
    }
}

#[cfg(feature = "libsql")]
impl Clone for LibsqlStatementCache {
    fn clone(&self) -> Self {
        Self::new()
    }
}

#[cfg(feature = "libsql")]
impl Default for LibsqlStatementCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "libsql")]
impl core::fmt::Debug for LibsqlStatementCache {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LibsqlStatementCache")
            .finish_non_exhaustive()
    }
}

/// A SQLite connection paired with its schema: the handle every query starts
/// from.
///
/// Each driver names it for its own connection type, such as
/// `drizzle::sqlite::rusqlite::Drizzle<Schema>`. Create one with
/// [`Drizzle::new`], start queries with [`select`](Self::select),
/// [`insert`](Self::insert), [`update`](Self::update), and
/// [`delete`](Self::delete), and reach the raw connection with
/// [`conn`](Self::conn).
#[derive(Debug)]
pub struct Drizzle<Conn, Schema = ()> {
    pub(crate) conn: Conn,
    pub(crate) schema: Schema,
    #[cfg(feature = "libsql")]
    pub(crate) libsql_statement_cache: LibsqlStatementCache,
}

impl<Conn: Clone, S: Clone> Clone for Drizzle<Conn, S> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            conn: self.conn.clone(),
            schema: self.schema.clone(),
            #[cfg(feature = "libsql")]
            libsql_statement_cache: self.libsql_statement_cache.clone(),
        }
    }
}

impl<Conn, Schema: Default> Drizzle<Conn, Schema> {
    /// Creates a new `Drizzle` instance over `conn`.
    ///
    /// Returns `(Drizzle, Schema)`, with the schema built by `Default`. The
    /// pattern that destructures the schema usually names its type. When
    /// nothing else names it, put the type on the call, and use `()` for a
    /// connection with no schema:
    ///
    /// ```
    /// # #[cfg(feature = "rusqlite")]
    /// # fn main() -> drizzle::Result<()> {
    /// use drizzle::sqlite::prelude::*;
    /// use drizzle::sqlite::rusqlite::Drizzle;
    /// use rusqlite::Connection;
    ///
    /// #[SQLiteTable]
    /// struct Users {
    ///     #[column(primary)]
    ///     id: i32,
    ///     name: String,
    /// }
    ///
    /// #[derive(SQLiteSchema)]
    /// struct Schema {
    ///     users: Users,
    /// }
    ///
    /// let (db, Schema { users }) = Drizzle::new(Connection::open_in_memory()?);
    /// db.create()?;
    /// db.insert(users).values([InsertUsers::new("Alice")]).execute()?;
    ///
    /// let (db, schema) = Drizzle::<Schema>::new(Connection::open_in_memory()?);
    /// db.create()?;
    /// db.insert(schema.users).values([InsertUsers::new("Bob")]).execute()?;
    ///
    /// let (db, ()) = Drizzle::new(Connection::open_in_memory()?);
    /// # let _ = db;
    /// # Ok(())
    /// # }
    /// # #[cfg(not(feature = "rusqlite"))]
    /// # fn main() {}
    /// ```
    #[inline]
    pub fn new(conn: Conn) -> (Self, Schema) {
        let drizzle = Self {
            conn,
            schema: Schema::default(),
            #[cfg(feature = "libsql")]
            libsql_statement_cache: LibsqlStatementCache::new(),
        };
        (drizzle, Schema::default())
    }
}

impl<Conn, S> AsRef<Self> for Drizzle<Conn, S> {
    #[inline]
    fn as_ref(&self) -> &Self {
        self
    }
}

impl<Conn, Schema> Drizzle<Conn, Schema> {
    /// Returns the wrapped connection, for calls drizzle does not cover.
    #[inline]
    pub const fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Returns the wrapped connection mutably.
    #[inline]
    pub fn conn_mut(&mut self) -> &mut Conn {
        // The caller may replace the connection; a statement cached on the old
        // one would keep running there.
        #[cfg(feature = "libsql")]
        self.libsql_statement_cache.clear();
        &mut self.conn
    }

    /// Returns the schema value this handle was created with.
    #[inline]
    pub const fn schema(&self) -> &Schema {
        &self.schema
    }

    start_methods! {
        (sqlite, drizzle_sqlite, SQLiteValue, SQLiteSchemaType);
        &'db Self; [&'db self] self;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// use drizzle::core::expr::eq;
        ///
        /// // `()` selects every column into the table's `Select*` model.
        /// let everyone: Vec<SelectUsers> = db.select(()).from(users).all()?;
        ///
        /// // A column or a tuple of columns selects just those.
        /// let names: Vec<String> = db.select(users.name).from(users).all()?;
        /// let pairs: Vec<(i64, String)> = db.select((users.id, users.name)).from(users).all()?;
        ///
        /// let query = db.select(users.name).from(users).r#where(eq(users.id, 1));
        /// assert_eq!(query.to_sql().sql(), r#"SELECT "users"."name" FROM "users" WHERE "users"."id" = ?"#);
        /// # Ok(())
        /// # }
        /// ```
        select;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// let query = db.select_distinct(users.name).from(users);
        /// assert_eq!(query.to_sql().sql(), r#"SELECT DISTINCT "users"."name" FROM "users""#);
        /// let names: Vec<String> = query.all()?;
        /// # Ok(())
        /// # }
        /// ```
        select_distinct;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// use drizzle::core::expr::{eq, gt};
        ///
        /// let adults: i64 = db.count(users).r#where(gt(users.age, 18)).get()?;
        /// assert_eq!(adults, 2);
        ///
        /// let authors: Vec<String> = db
        ///     .select(users.name)
        ///     .from(users)
        ///     .r#where(gt(db.count(posts).r#where(eq(posts.author_id, users.id)), 0))
        ///     .all()?;
        /// assert_eq!(authors, ["Alex Smith"]);
        ///
        /// use drizzle::core::expr::alias;
        ///
        /// let post_counts: Vec<(String, Option<i64>)> = db
        ///     .select((
        ///         users.name,
        ///         alias(db.count(posts).r#where(eq(posts.author_id, users.id)), "posts"),
        ///     ))
        ///     .from(users)
        ///     .r#where(gt(users.age, 18))
        ///     .all()?;
        /// assert_eq!(
        ///     post_counts,
        ///     [("Alex Smith".to_string(), Some(2)), ("Alice".to_string(), Some(0))]
        /// );
        /// # Ok(())
        /// # }
        /// ```
        ///
        /// A subquery selected as a column must select one column:
        ///
        /// ```compile_fail
        /// # mod app { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/readme/sqlite.rs")); }
        /// # use app::*;
        /// # fn main() -> drizzle::Result<()> {
        /// # let (db, Schema { users, posts, .. }) = app::database()?;
        /// let rows: Vec<(i64, Option<(i64, String)>)> = db
        ///     .select((users.id, db.select((posts.id, posts.title)).from(posts)))
        ///     .from(users)
        ///     .all()?;
        /// # Ok(())
        /// # }
        /// ```
        count;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// let query = db.insert(users).value(InsertUsers::new("Dana", 41));
        /// assert_eq!(query.to_sql().sql(), r#"INSERT INTO "users" ("name", "age") VALUES (?, ?)"#);
        /// query.execute()?;
        /// # Ok(())
        /// # }
        /// ```
        insert;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// use drizzle::core::expr::eq;
        ///
        /// let query = db
        ///     .update(users)
        ///     .set(UpdateUsers::default().with_age(27))
        ///     .r#where(eq(users.id, 1));
        /// assert_eq!(query.to_sql().sql(), r#"UPDATE "users" SET "age" = ? WHERE "users"."id" = ?"#);
        /// assert_eq!(query.execute()?, 1);
        /// # Ok(())
        /// # }
        /// ```
        update;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// use drizzle::core::expr::eq;
        ///
        /// let query = db.delete(comments).r#where(eq(comments.id, 1));
        /// assert_eq!(query.to_sql().sql(), r#"DELETE FROM "comments" WHERE "comments"."id" = ?"#);
        /// assert_eq!(query.execute()?, 1);
        /// # Ok(())
        /// # }
        /// ```
        delete;
        ///
        /// # Examples
        ///
        /// ```
        #[doc = include_str!("example.txt")]
        /// use drizzle::core::expr::gt;
        /// use drizzle::sqlite::prelude::tag;
        ///
        /// tag!(Adults, "adults");
        ///
        /// let adults = db
        ///     .select((users.id, users.name))
        ///     .from(users)
        ///     .r#where(gt(users.age, 18))
        ///     .into_cte(Adults);
        ///
        /// let (id, name) = adults.fields();
        /// let names: Vec<(i64, String)> = db.with(&adults).select((id, name)).from(&adults).all()?;
        /// assert_eq!(names.len(), 2);
        /// # Ok(())
        /// # }
        /// ```
        with;
    }
}

#[cfg(all(feature = "sqlite", feature = "query"))]
impl<Conn, Schema> Drizzle<Conn, Schema> {
    /// Starts a relational query on `table` (requires the `query` feature).
    ///
    /// Relations come from foreign keys: `#[column(references = Users::id)]` on
    /// `Posts::author_id` gives `users.author_posts()` (one-to-many) and
    /// `posts.author()` (many-to-one). Results nest the related rows as fields.
    ///
    /// # Examples
    ///
    /// ```
    #[doc = include_str!("example.txt")]
    /// use drizzle::core::expr::eq;
    ///
    /// // Each user, with their posts.
    /// let everyone = db.query(users).with(users.author_posts()).find_many()?;
    /// assert_eq!(everyone.len(), 3);
    ///
    /// let alex = db
    ///     .query(users)
    ///     .with(users.author_posts())
    ///     .r#where(eq(users.name, "Alex Smith"))
    ///     .find_first()?
    ///     .expect("Alex exists");
    /// assert_eq!(alex.author_posts.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    pub fn query<'a, T>(&self, _table: T) -> DrizzleQueryBuilder<'_, 'a, &Self, Schema, T>
    where
        T: drizzle_core::query::QueryTable,
    {
        DrizzleQueryBuilder::new(self)
    }
}

#[cfg(any(
    feature = "rusqlite",
    feature = "libsql",
    feature = "turso",
    feature = "d1",
    feature = "durable"
))]
impl<Conn: crate::builder::prepared::PreparedDriver, Schema> crate::builder::prepared::Prepares
    for &Drizzle<Conn, Schema>
{
    type PreparedDriver = Conn;
}
