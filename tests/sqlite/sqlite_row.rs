//! Rows as D1 and Durable Objects return them.

use std::sync::Arc;

use drizzle::core::FromDrizzleRow;
use drizzle::sqlite::prelude::*;
use drizzle::sqlite::row::SQLiteRow;

#[derive(SQLiteEnum, Default, Clone, Copy, Debug, PartialEq)]
enum Level {
    #[default]
    Low,
    High,
}

#[SQLiteTable(NAME = "row_items")]
struct Item {
    #[column(PRIMARY)]
    id: i64,
    label: String,
    active: bool,
    #[column(ENUM)]
    level: Level,
    data: Vec<u8>,
    note: Option<String>,
}

#[derive(SQLiteFromRow, Debug, PartialEq)]
#[from(Item)]
struct Labelled {
    id: i64,
    #[column(Item::label)]
    title: String,
}

#[derive(SQLiteFromRow, Debug, PartialEq)]
struct Named {
    title: String,
    id: i64,
}

fn row(columns: &[&str], values: Vec<OwnedSQLiteValue>) -> SQLiteRow {
    let columns: Arc<[String]> = columns.iter().map(ToString::to_string).collect();
    SQLiteRow::new(columns, values)
}

fn item(id: i64) -> Vec<OwnedSQLiteValue> {
    vec![
        id.into(),
        "x".to_string().into(),
        OwnedSQLiteValue::Integer(1),
        "High".to_string().into(),
        vec![0_u8, 255].into(),
        OwnedSQLiteValue::Null,
    ]
}

const COLUMNS: &[&str] = &["id", "label", "active", "level", "data", "note"];

#[test]
fn model_decodes_by_position() {
    let row = row(COLUMNS, item(7));
    let item = SelectItem::try_from(&row).unwrap();
    assert_eq!((item.id, item.label.as_str()), (7, "x"));
    assert_eq!((item.active, item.level), (true, Level::High));
    assert_eq!((item.data, item.note), (vec![0, 255], None));
}

#[test]
fn joined_models_share_column_names() {
    let columns: Vec<_> = [COLUMNS, COLUMNS].concat();
    let missing = vec![OwnedSQLiteValue::Null; COLUMNS.len()];

    let both = row(&columns, [item(1), item(2)].concat());
    let (left, right): (SelectItem, Option<SelectItem>) =
        FromDrizzleRow::from_row_at(&both, 0).unwrap();
    assert_eq!((left.id, right.map(|item| item.id)), (1, Some(2)));

    let unmatched = row(&columns, [item(1), missing].concat());
    let (_, right): (SelectItem, Option<SelectItem>) =
        FromDrizzleRow::from_row_at(&unmatched, 0).unwrap();
    assert!(right.is_none());
}

#[test]
fn from_row_structs() {
    // The query builder decodes a struct tied to a table by position.
    let positional = row(&["", ""], vec![3.into(), "a".to_string().into()]);
    let expected = Labelled {
        id: 3,
        title: "a".into(),
    };
    assert_eq!(Labelled::from_row_at(&positional, 0).unwrap(), expected);

    // Raw queries, and any other struct, read columns by field name.
    let named = row(&["id", "title"], vec![3.into(), "a".to_string().into()]);
    assert_eq!(Labelled::try_from(&named).unwrap(), expected);
    let expected = Named {
        title: "a".into(),
        id: 3,
    };
    assert_eq!(Named::try_from(&named).unwrap(), expected);
}

#[test]
fn wrong_values_are_errors() {
    let mut values = item(1);
    values[1] = OwnedSQLiteValue::Null;
    assert!(SelectItem::try_from(&row(COLUMNS, values)).is_err());
    assert!(SelectItem::try_from(&row(&["id"], vec![1.into()])).is_err());
}
