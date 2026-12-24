//! Macro context and helper methods for `SQLite` table generation.
//!
//! Provides the `MacroContext` struct which holds all information needed
//! for code generation, along with helper methods that serve as the
//! single source of truth for field analysis decisions.

use super::attributes::TableAttributes;
use crate::common::table_constraints::{Check, TableConstraints, UniqueKey};
use crate::sqlite::field::FieldInfo;
use proc_macro2::Ident;
use syn::Visibility;

/// Context struct holding all information needed for macro generation.
///
/// This provides helper methods to reduce code duplication and improve maintainability
/// by centralizing decisions about field handling.
pub struct MacroContext<'a> {
    pub(crate) struct_ident: &'a Ident,
    pub(crate) struct_vis: &'a Visibility,
    pub(crate) table_name: String,
    pub(crate) field_infos: &'a [FieldInfo<'a>],
    pub(crate) select_model_ident: Ident,
    pub(crate) select_model_partial_ident: Ident,
    pub(crate) insert_model_ident: Ident,
    pub(crate) update_model_ident: Ident,
    /// Table attributes (strict, `without_rowid`, etc.)
    pub(crate) attrs: &'a TableAttributes,
    pub(crate) is_composite_pk: bool,
}

impl MacroContext<'_> {
    // =========================================================================
    // Core Field Analysis Methods - Single Source of Truth
    // =========================================================================

    /// Determines if a field can auto-increment (INTEGER PRIMARY KEY in regular tables, excluding enums)
    pub(crate) fn can_field_autoincrement(&self, field: &FieldInfo) -> bool {
        field.is_rowid_alias(self.attrs.without_rowid)
    }

    /// Determines if a field should be optional in the Insert model
    pub(crate) fn is_field_optional_in_insert(&self, field: &FieldInfo) -> bool {
        // Nullable fields are always optional
        if field.is_nullable {
            return true;
        }

        // Generated columns are computed by SQLite and are not insertable.
        if field.generated_column.is_some() {
            return true;
        }

        // Fields with explicit defaults (SQL or runtime) are optional
        if field.has_default || field.default_fn.is_some() {
            return true;
        }

        // Primary key fields that can auto-increment are optional
        self.can_field_autoincrement(field)
    }
}

impl<'a> TableConstraints for MacroContext<'a> {
    type Field = FieldInfo<'a>;

    const UNIQUE_SUFFIX: &'static str = "_unique";

    fn struct_ident(&self) -> &Ident {
        self.struct_ident
    }

    fn struct_vis(&self) -> &Visibility {
        self.struct_vis
    }

    fn table_name(&self) -> &str {
        &self.table_name
    }

    fn fields(&self) -> &[Self::Field] {
        self.field_infos
    }

    fn field_check(field: &Self::Field) -> Option<&String> {
        field.check_constraint.as_ref()
    }

    fn unique_keys(&self) -> impl Iterator<Item = UniqueKey<'_>> {
        self.attrs
            .unique_constraints
            .iter()
            .map(|unique| UniqueKey {
                columns: &unique.columns,
                name: unique.name.as_ref(),
                deferrable: false,
                initially_deferred: false,
            })
    }

    fn checks(&self) -> impl ExactSizeIterator<Item = Check<'_>> {
        self.attrs.check_constraints.iter().map(|check| Check {
            name: check.name.as_ref(),
            expr: &check.expr,
        })
    }
}
