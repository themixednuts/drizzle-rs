//! What SQLite adds to the view macro.

use drizzle_migrations::attributes::ViewAttributes;
use drizzle_migrations::attributes::sqlite::{Table as TableKeys, View};

use super::table::SQLite;
use crate::common::table::Table;
use crate::common::view::{CreateView, ViewDialect};

impl ViewDialect for SQLite {
    type ViewKeys = View;

    fn table_keys(_attrs: &ViewAttributes<View>) -> TableKeys {
        TableKeys::default()
    }

    fn create_view(view: &Table<Self>, _attrs: &ViewAttributes<View>) -> CreateView {
        let name = view.name.replace('"', "\"\"");
        CreateView::Around {
            prefix: format!("CREATE VIEW \"{name}\" AS "),
            suffix: ";",
        }
    }
}
