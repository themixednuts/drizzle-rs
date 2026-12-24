use drizzle_core::error::Result;

/// Rows returned by `.rows()` on the rusqlite, D1 and Durable Objects drivers.
///
/// Every row was fetched and decoded before the query returned, so iterating
/// never touches the database and every `Result<R>` item is `Ok`.
pub struct Rows<R> {
    rows: alloc::vec::IntoIter<R>,
}

impl<R> Rows<R> {
    pub(crate) fn new(rows: alloc::vec::Vec<R>) -> Self {
        Self {
            rows: rows.into_iter(),
        }
    }
}

impl<R> Iterator for Rows<R> {
    type Item = Result<R>;

    fn next(&mut self) -> Option<Self::Item> {
        self.rows.next().map(Ok)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.rows.size_hint()
    }
}

impl<R> ExactSizeIterator for Rows<R> {}

/// Defines the lazily fetched rows of an async SQLite driver.
#[cfg(any(feature = "libsql", feature = "turso"))]
macro_rules! async_rows {
    ($(#[$meta:meta])* $name:ident, $driver:ident) => {
        $(#[$meta])*
        pub struct $name<R> {
            rows: $driver::Rows,
            sql: Box<str>,
            param_count: usize,
            decode: fn(&$driver::Row) -> Result<R>,
        }

        impl<R> $name<R> {
            pub(crate) fn new(
                rows: $driver::Rows,
                sql: impl Into<Box<str>>,
                param_count: usize,
                decode: fn(&$driver::Row) -> Result<R>,
            ) -> Self {
                Self {
                    rows,
                    sql: sql.into(),
                    param_count,
                    decode,
                }
            }

            /// Fetches and decodes the next row, or returns `None` after the
            /// last one.
            ///
            /// # Errors
            ///
            /// Returns an error, with the query's SQL, when fetching the row
            /// fails, or a decode error when it does not fit `R`.
            pub async fn next(&mut self) -> Result<Option<R>> {
                use drizzle_core::error::ResultExt as _;

                let row = self.rows.next().await.with_query(|| {
                    drizzle_core::error::QueryContext {
                        sql: self.sql.as_ref().into(),
                        params: Box::default(),
                        param_count: self.param_count,
                    }
                })?;
                row.map(|row| (self.decode)(&row)).transpose()
            }

            /// Fetches and decodes every remaining row into `C`, such as a
            /// `Vec<R>`.
            ///
            /// # Errors
            ///
            /// Returns the first error from [`next`](Self::next).
            pub async fn collect<C>(mut self) -> Result<C>
            where
                C: Default + Extend<R>,
            {
                let mut results = C::default();
                while let Some(row) = self.next().await? {
                    results.extend(::core::iter::once(row));
                }
                Ok(results)
            }
        }
    };
}

#[cfg(feature = "libsql")]
async_rows! {
    /// Rows returned by `.rows()` on the libsql driver, fetched and decoded one
    /// at a time.
    ///
    /// Read them with [`next`](Self::next) or gather them with
    /// [`collect`](Self::collect).
    LibsqlRows, libsql
}

#[cfg(feature = "turso")]
async_rows! {
    /// Rows returned by `.rows()` on the turso driver, fetched and decoded one
    /// at a time.
    ///
    /// Read them with [`next`](Self::next) or gather them with
    /// [`collect`](Self::collect).
    TursoRows, turso
}
