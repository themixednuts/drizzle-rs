//! What a diff entry is about: [`EntityKind`] and [`DiffType`].

use std::fmt;

/// The kind of a DDL entity (table, column, index, ...).
///
/// [`as_str`](Self::as_str) gives the snapshot JSON name (`"tables"`,
/// `"fks"`, ...).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum EntityKind {
    /// A PostgreSQL schema (`"schemas"`).
    Schema = 0,
    /// An enum type (`"enums"`).
    Enum = 1,
    /// A sequence (`"sequences"`).
    Sequence = 2,
    /// A role (`"roles"`).
    Role = 3,

    /// A table (`"tables"`).
    Table = 10,
    /// A column (`"columns"`).
    Column = 11,
    /// An index (`"indexes"`).
    Index = 12,
    /// A foreign key (`"fks"`).
    ForeignKey = 13,
    /// A primary key (`"pks"`).
    PrimaryKey = 14,
    /// A unique constraint (`"uniques"`).
    UniqueConstraint = 15,
    /// A check constraint (`"checks"`).
    CheckConstraint = 16,

    /// A row-level security policy (`"policies"`).
    Policy = 20,
    /// A view (`"views"`).
    View = 21,
}

impl EntityKind {
    /// Returns the snapshot JSON name, e.g. `"tables"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Schema => "schemas",
            Self::Enum => "enums",
            Self::Sequence => "sequences",
            Self::Role => "roles",
            Self::Table => "tables",
            Self::Column => "columns",
            Self::Index => "indexes",
            Self::ForeignKey => "fks",
            Self::PrimaryKey => "pks",
            Self::UniqueConstraint => "uniques",
            Self::CheckConstraint => "checks",
            Self::Policy => "policies",
            Self::View => "views",
        }
    }

    /// Parses a snapshot JSON name; `None` if unknown.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "schemas" => Some(Self::Schema),
            "enums" => Some(Self::Enum),
            "sequences" => Some(Self::Sequence),
            "roles" => Some(Self::Role),
            "tables" => Some(Self::Table),
            "columns" => Some(Self::Column),
            "indexes" => Some(Self::Index),
            "fks" => Some(Self::ForeignKey),
            "pks" => Some(Self::PrimaryKey),
            "uniques" => Some(Self::UniqueConstraint),
            "checks" => Some(Self::CheckConstraint),
            "policies" => Some(Self::Policy),
            "views" => Some(Self::View),
            _ => None,
        }
    }
}

impl std::str::FromStr for EntityKind {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

impl fmt::Display for EntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// The kind of change a diff entry describes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DiffType {
    /// The entity is new.
    Create,
    /// The entity was removed.
    Drop,
    /// The entity changed.
    Alter,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr as _;

    #[test]
    fn test_entity_kind_str() {
        assert_eq!(EntityKind::Table.as_str(), "tables");
        assert_eq!(EntityKind::Column.as_str(), "columns");
        assert_eq!(EntityKind::ForeignKey.as_str(), "fks");
    }

    #[test]
    fn test_entity_kind_parse() {
        assert_eq!(EntityKind::from_str("tables"), Ok(EntityKind::Table));
        assert_eq!(EntityKind::from_str("columns"), Ok(EntityKind::Column));
        assert_eq!(EntityKind::from_str("invalid"), Err(()));
    }
}
