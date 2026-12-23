use drizzle_core::error::Result;

/// Rows returned by `.rows()` on the PostgreSQL drivers: fetched up front,
/// decoded into `R` as you iterate.
pub struct DecodeRows<RowT, R> {
    rows: alloc::vec::IntoIter<RowT>,
    decode: fn(&RowT) -> Result<R>,
}

impl<RowT, R> DecodeRows<RowT, R> {
    pub(crate) fn new(rows: alloc::vec::Vec<RowT>, decode: fn(&RowT) -> Result<R>) -> Self {
        Self {
            rows: rows.into_iter(),
            decode,
        }
    }
}

impl<RowT, R> Iterator for DecodeRows<RowT, R> {
    type Item = Result<R>;

    fn next(&mut self) -> Option<Self::Item> {
        self.rows.next().map(|row| (self.decode)(&row))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.rows.size_hint()
    }
}

impl<RowT, R> ExactSizeIterator for DecodeRows<RowT, R> {}
