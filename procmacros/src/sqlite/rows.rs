//! The row types of the `SQLite` drivers that are enabled.

use crate::common::driver_row::DriverRow;
use proc_macro2::TokenStream;
use quote::quote;

pub struct SQLiteDriverRow {
    pub row: DriverRow,
    /// Whether the row implements `DrizzleRowByName`.
    pub by_name: bool,
}

/// One entry per enabled driver, except that D1 and Durable Objects share
/// `SQLiteRow`.
///
/// The features are this crate's: a `#[cfg(feature = ...)]` in the expansion
/// would test the user's crate instead.
pub fn driver_rows() -> Vec<SQLiteDriverRow> {
    let mut rows = Vec::new();
    let mut add = |enabled: bool, generics: TokenStream, ty: TokenStream, by_name: bool| {
        if enabled {
            let row = DriverRow { generics, ty };
            rows.push(SQLiteDriverRow { row, by_name });
        }
    };
    add(
        cfg!(feature = "rusqlite"),
        quote!(<'__drizzle_r>),
        quote!(drizzle::sqlite::rusqlite::Row<'__drizzle_r>),
        true,
    );
    add(
        cfg!(feature = "libsql"),
        quote!(),
        quote!(drizzle::sqlite::libsql::Row),
        true,
    );
    add(
        cfg!(feature = "turso"),
        quote!(),
        quote!(drizzle::sqlite::turso::Row),
        false,
    );
    add(
        cfg!(any(feature = "d1", feature = "durable")),
        quote!(),
        quote!(drizzle::sqlite::row::SQLiteRow),
        true,
    );
    rows
}
