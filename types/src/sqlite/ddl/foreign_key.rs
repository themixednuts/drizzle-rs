//! `SQLite` foreign keys: [`ForeignKeyDef`] (const) and [`ForeignKey`]
//! (runtime).

use crate::alloc_prelude::*;

// =============================================================================
// Shared Types
// =============================================================================

/// Foreign key `ON DELETE` / `ON UPDATE` action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ReferentialAction {
    /// `NO ACTION` (the default)
    #[default]
    NoAction,
    /// `RESTRICT`
    Restrict,
    /// `CASCADE`
    Cascade,
    /// `SET NULL`
    SetNull,
    /// `SET DEFAULT`
    SetDefault,
}

impl ReferentialAction {
    /// Returns the SQL keywords, such as `"SET NULL"`.
    #[must_use]
    pub const fn as_sql(&self) -> &'static str {
        match self {
            Self::NoAction => "NO ACTION",
            Self::Restrict => "RESTRICT",
            Self::Cascade => "CASCADE",
            Self::SetNull => "SET NULL",
            Self::SetDefault => "SET DEFAULT",
        }
    }

    /// Parses the SQL keywords, ignoring case. Returns `None` for anything
    /// else.
    #[must_use]
    pub fn from_sql(s: &str) -> Option<Self> {
        match s.to_uppercase().as_str() {
            "NO ACTION" => Some(Self::NoAction),
            "RESTRICT" => Some(Self::Restrict),
            "CASCADE" => Some(Self::Cascade),
            "SET NULL" => Some(Self::SetNull),
            "SET DEFAULT" => Some(Self::SetDefault),
            _ => None,
        }
    }
}

// =============================================================================
// Const-friendly Definition Type
// =============================================================================

/// A foreign key that can be built in a `const`.
///
/// # Examples
///
/// ```
/// use drizzle_types::sqlite::ddl::{ForeignKeyDef, ReferentialAction};
/// use std::borrow::Cow;
///
/// const COLS: &[Cow<'static, str>] = &[Cow::Borrowed("user_id")];
/// const REFS: &[Cow<'static, str>] = &[Cow::Borrowed("id")];
///
/// const FK: ForeignKeyDef = ForeignKeyDef::new("posts", "fk_posts_user")
///     .columns(COLS)
///     .references("users", REFS)
///     .on_delete(ReferentialAction::Cascade);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ForeignKeyDef {
    /// Parent table name
    pub table: &'static str,
    /// Constraint name
    pub name: &'static str,
    /// Source columns
    pub columns: &'static [Cow<'static, str>],
    /// Referenced table name
    pub table_to: &'static str,
    /// Referenced columns
    pub columns_to: &'static [Cow<'static, str>],
    /// ON DELETE action
    pub on_delete: Option<ReferentialAction>,
    /// ON UPDATE action
    pub on_update: Option<ReferentialAction>,
    /// Whether the key is checked when the transaction commits
    /// (`DEFERRABLE INITIALLY DEFERRED`)
    pub initially_deferred: bool,
    /// Whether the user gave the constraint name (rather than it being generated)
    pub name_explicit: bool,
}

impl ForeignKeyDef {
    /// Creates a foreign key with no columns; set them with
    /// [`columns`](Self::columns()) and [`references`](Self::references).
    #[must_use]
    pub const fn new(table: &'static str, name: &'static str) -> Self {
        Self {
            table,
            name,
            columns: &[],
            table_to: "",
            columns_to: &[],
            on_delete: None,
            on_update: None,
            initially_deferred: false,
            name_explicit: false,
        }
    }

    /// Sets the referencing columns.
    #[must_use]
    pub const fn columns(self, cols: &'static [Cow<'static, str>]) -> Self {
        Self {
            columns: cols,
            ..self
        }
    }

    /// Sets the referenced table and columns.
    #[must_use]
    pub const fn references(
        self,
        table: &'static str,
        columns: &'static [Cow<'static, str>],
    ) -> Self {
        Self {
            table_to: table,
            columns_to: columns,
            ..self
        }
    }

    /// Sets the `ON DELETE` action.
    #[must_use]
    pub const fn on_delete(self, action: ReferentialAction) -> Self {
        Self {
            on_delete: Some(action),
            ..self
        }
    }

    /// Sets the `ON UPDATE` action.
    #[must_use]
    pub const fn on_update(self, action: ReferentialAction) -> Self {
        Self {
            on_update: Some(action),
            ..self
        }
    }

    /// Leaves the check until the transaction commits.
    #[must_use]
    pub const fn initially_deferred(self) -> Self {
        Self {
            initially_deferred: true,
            ..self
        }
    }

    /// Marks the name as given by the user.
    #[must_use]
    pub const fn explicit_name(self) -> Self {
        Self {
            name_explicit: true,
            ..self
        }
    }

    /// Converts to the runtime [`ForeignKey`].
    #[must_use]
    pub const fn into_foreign_key(self) -> ForeignKey {
        ForeignKey {
            table: Cow::Borrowed(self.table),
            name: Cow::Borrowed(self.name),
            columns: Cow::Borrowed(self.columns),
            table_to: Cow::Borrowed(self.table_to),
            columns_to: Cow::Borrowed(self.columns_to),
            on_delete: match self.on_delete {
                Some(a) => Some(Cow::Borrowed(a.as_sql())),
                None => None,
            },
            on_update: match self.on_update {
                Some(a) => Some(Cow::Borrowed(a.as_sql())),
                None => None,
            },
            initially_deferred: self.initially_deferred,
            name_explicit: self.name_explicit,
        }
    }
}

impl Default for ForeignKeyDef {
    fn default() -> Self {
        Self::new("", "")
    }
}

// =============================================================================
// Runtime Type for Serde
// =============================================================================

/// A foreign key, as stored in migration snapshots.
///
/// Actions are stored as SQL keywords (`"CASCADE"`, ...); `None` means not
/// written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKey {
    /// Parent table name
    pub table: Cow<'static, str>,

    /// Constraint name
    pub name: Cow<'static, str>,

    /// Source columns
    pub columns: Cow<'static, [Cow<'static, str>]>,

    /// Referenced table name
    pub table_to: Cow<'static, str>,

    /// Referenced columns
    pub columns_to: Cow<'static, [Cow<'static, str>]>,

    /// ON DELETE action (as SQL string)
    pub on_delete: Option<Cow<'static, str>>,

    /// ON UPDATE action (as SQL string)
    pub on_update: Option<Cow<'static, str>>,

    /// Whether the key is checked when the transaction commits
    /// (`DEFERRABLE INITIALLY DEFERRED`)
    pub initially_deferred: bool,

    /// Whether the user gave the constraint name (rather than it being generated)
    pub name_explicit: bool,
}

impl ForeignKey {
    /// Creates a foreign key with no actions.
    #[must_use]
    pub fn new(
        table: impl Into<Cow<'static, str>>,
        name: impl Into<Cow<'static, str>>,
        columns: impl Into<Cow<'static, [Cow<'static, str>]>>,
        table_to: impl Into<Cow<'static, str>>,
        columns_to: impl Into<Cow<'static, [Cow<'static, str>]>>,
    ) -> Self {
        Self {
            table: table.into(),
            name: name.into(),
            columns: columns.into(),
            table_to: table_to.into(),
            columns_to: columns_to.into(),
            on_delete: None,
            on_update: None,
            initially_deferred: false,
            name_explicit: false,
        }
    }

    /// Creates a foreign key with no actions from owned strings.
    #[must_use]
    pub fn from_strings(
        table: String,
        name: String,
        columns: Vec<String>,
        table_to: String,
        columns_to: Vec<String>,
    ) -> Self {
        Self {
            table: Cow::Owned(table),
            name: Cow::Owned(name),
            columns: Cow::Owned(columns.into_iter().map(Cow::Owned).collect()),
            table_to: Cow::Owned(table_to),
            columns_to: Cow::Owned(columns_to.into_iter().map(Cow::Owned).collect()),
            on_delete: None,
            on_update: None,
            initially_deferred: false,
            name_explicit: false,
        }
    }

    /// Sets the `ON DELETE` action, as SQL keywords.
    #[must_use]
    pub fn on_delete(mut self, action: impl Into<Cow<'static, str>>) -> Self {
        self.on_delete = Some(action.into());
        self
    }

    /// Sets the `ON UPDATE` action, as SQL keywords.
    #[must_use]
    pub fn on_update(mut self, action: impl Into<Cow<'static, str>>) -> Self {
        self.on_update = Some(action.into());
        self
    }

    /// Leaves the check until the transaction commits.
    #[must_use]
    pub const fn initially_deferred(mut self) -> Self {
        self.initially_deferred = true;
        self
    }

    /// Returns the constraint name.
    #[inline]
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the table name.
    #[inline]
    #[must_use]
    pub fn table(&self) -> &str {
        &self.table
    }
}

impl Default for ForeignKey {
    fn default() -> Self {
        Self::new(
            "",
            "",
            &[] as &[Cow<'static, str>],
            "",
            &[] as &[Cow<'static, str>],
        )
    }
}

impl From<ForeignKeyDef> for ForeignKey {
    fn from(def: ForeignKeyDef) -> Self {
        def.into_foreign_key()
    }
}

// =============================================================================
// Serde Implementation
// =============================================================================

#[cfg(feature = "serde")]
mod serde_impl {
    use super::{Cow, ForeignKey, String, Vec};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    impl Serialize for ForeignKey {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            use serde::ser::SerializeStruct;
            let fields = 8 + usize::from(self.initially_deferred);
            let mut state = serializer.serialize_struct("ForeignKey", fields)?;
            state.serialize_field("table", &*self.table)?;
            state.serialize_field("name", &*self.name)?;
            let cols: Vec<&str> = self.columns.iter().map(AsRef::as_ref).collect();
            state.serialize_field("columns", &cols)?;
            state.serialize_field("tableTo", &*self.table_to)?;
            let cols_to: Vec<&str> = self.columns_to.iter().map(AsRef::as_ref).collect();
            state.serialize_field("columnsTo", &cols_to)?;
            state.serialize_field("onDelete", &self.on_delete.as_deref())?;
            state.serialize_field("onUpdate", &self.on_update.as_deref())?;
            // drizzle-kit's snapshots do not have this field.
            if self.initially_deferred {
                state.serialize_field("initiallyDeferred", &true)?;
            }
            state.serialize_field("nameExplicit", &self.name_explicit)?;
            state.end()
        }
    }

    impl<'de> Deserialize<'de> for ForeignKey {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: Deserializer<'de>,
        {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Helper {
                table: String,
                name: String,
                #[serde(default)]
                columns: Vec<String>,
                table_to: String,
                #[serde(default)]
                columns_to: Vec<String>,
                #[serde(default)]
                on_delete: Option<String>,
                #[serde(default)]
                on_update: Option<String>,
                #[serde(default)]
                initially_deferred: bool,
                #[serde(default)]
                name_explicit: bool,
            }

            let helper = Helper::deserialize(deserializer)?;
            Ok(Self {
                table: Cow::Owned(helper.table),
                name: Cow::Owned(helper.name),
                columns: Cow::Owned(helper.columns.into_iter().map(Cow::Owned).collect()),
                table_to: Cow::Owned(helper.table_to),
                columns_to: Cow::Owned(helper.columns_to.into_iter().map(Cow::Owned).collect()),
                on_delete: helper.on_delete.map(Cow::Owned),
                on_update: helper.on_update.map(Cow::Owned),
                initially_deferred: helper.initially_deferred,
                name_explicit: helper.name_explicit,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_const_foreign_key_def() {
        const COLS: &[Cow<'static, str>] = &[Cow::Borrowed("user_id")];
        const REFS: &[Cow<'static, str>] = &[Cow::Borrowed("id")];

        const FK: ForeignKeyDef = ForeignKeyDef::new("posts", "fk_posts_user")
            .columns(COLS)
            .references("users", REFS)
            .on_delete(ReferentialAction::Cascade);

        assert_eq!(FK.name, "fk_posts_user");
        assert_eq!(FK.table, "posts");
        assert_eq!(FK.on_delete, Some(ReferentialAction::Cascade));
    }

    #[test]
    fn test_foreign_key_def_to_foreign_key() {
        const COLS: &[Cow<'static, str>] = &[Cow::Borrowed("user_id")];
        const REFS: &[Cow<'static, str>] = &[Cow::Borrowed("id")];

        const DEF: ForeignKeyDef = ForeignKeyDef::new("posts", "fk_posts_user")
            .columns(COLS)
            .references("users", REFS);

        let fk = DEF.into_foreign_key();
        assert_eq!(fk.name(), "fk_posts_user");
        assert_eq!(fk.columns.len(), 1);
    }

    #[test]
    fn test_const_into_foreign_key() {
        const COLS: &[Cow<'static, str>] = &[Cow::Borrowed("user_id")];
        const REFS: &[Cow<'static, str>] = &[Cow::Borrowed("id")];

        const DEF: ForeignKeyDef = ForeignKeyDef::new("posts", "fk_posts_user")
            .columns(COLS)
            .references("users", REFS);
        const FK: ForeignKey = DEF.into_foreign_key();

        assert_eq!(&*FK.name, "fk_posts_user");
        assert_eq!(FK.columns.len(), 1);
    }

    #[test]
    fn test_from_strings() {
        let fk = ForeignKey::from_strings(
            "posts".to_string(),
            "fk_posts_user".to_string(),
            vec!["user_id".to_string()],
            "users".to_string(),
            vec!["id".to_string()],
        );
        assert_eq!(fk.table(), "posts");
        assert_eq!(fk.name(), "fk_posts_user");
        assert_eq!(fk.columns.len(), 1);
    }

    #[test]
    fn test_referential_action_sql() {
        assert_eq!(ReferentialAction::Cascade.as_sql(), "CASCADE");
        assert_eq!(ReferentialAction::SetNull.as_sql(), "SET NULL");
    }
}
