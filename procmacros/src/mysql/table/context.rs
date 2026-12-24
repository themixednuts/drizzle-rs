use syn::{Ident, Visibility};

use super::attributes::{CompositeForeignKeyAttr, TableAttributes};
use crate::common::table_constraints::{Check, TableConstraints, UniqueKey};
use crate::mysql::field::FieldInfo;

pub struct MacroContext<'a> {
    pub struct_ident: &'a Ident,
    pub struct_vis: &'a Visibility,
    pub table_name: String,
    pub table_comment: Option<String>,
    pub field_infos: &'a [FieldInfo],
    pub select_model_ident: Ident,
    pub select_model_partial_ident: Ident,
    pub insert_model_ident: Ident,
    pub update_model_ident: Ident,
    pub attrs: &'a TableAttributes,
}

impl MacroContext<'_> {
    /// SQL names of a table-level foreign key's source columns.
    pub(crate) fn composite_foreign_key_columns(
        &self,
        foreign_key: &CompositeForeignKeyAttr,
    ) -> Vec<String> {
        self.column_names(&foreign_key.source_columns)
    }

    /// Default name of the column-level foreign key on `field`; the schema
    /// parser derives the same name.
    pub(crate) fn column_foreign_key_name(&self, field: &FieldInfo) -> String {
        drizzle_types::mysql::names::foreign_key_name(
            &self.table_name,
            &[field.column_name.as_str()],
        )
    }

    /// Default name of the `index`-th table-level foreign key: named after
    /// its first column unless another foreign key on this table would get
    /// the same name, then after all of its columns.
    pub(crate) fn composite_foreign_key_name(&self, index: usize) -> String {
        let foreign_key = &self.attrs.composite_foreign_keys[index];
        if let Some(name) = &foreign_key.name {
            return name.clone();
        }
        let columns = self.composite_foreign_key_columns(foreign_key);
        let first = columns.first();
        let collides =
            self.field_infos
                .iter()
                .any(|field| field.foreign_key.is_some() && Some(&field.column_name) == first)
                || self.attrs.composite_foreign_keys.iter().enumerate().any(
                    |(other, foreign_key)| {
                        other != index
                            && self.composite_foreign_key_columns(foreign_key).first() == first
                    },
                );
        let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
        drizzle_types::mysql::names::foreign_key_name(
            &self.table_name,
            drizzle_types::mysql::names::composite_foreign_key_name_columns(&columns, collides),
        )
    }

    pub(crate) const fn is_field_optional_in_insert(field: &FieldInfo) -> bool {
        field.is_nullable
            || field.has_default
            || field.default_fn.is_some()
            || field.is_auto_increment
            || field.generated_column.is_some()
    }
}

impl TableConstraints for MacroContext<'_> {
    type Field = FieldInfo;

    const UNIQUE_SUFFIX: &'static str = "_key";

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
