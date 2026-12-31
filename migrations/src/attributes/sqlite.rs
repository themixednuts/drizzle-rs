//! What SQLite adds to the schema attributes.

use drizzle_types::Dialect;
use drizzle_types::parens::parenthesize;
use drizzle_types::sqlite::SQLiteType;
use drizzle_types::sqlite::ddl::{IndexColumn, KeyColumn, collation_sql};
use syn::parse::{Parse, ParseStream};
use syn::{Error, Result, Type};

use super::default::Literal;
use super::{
    ColumnAttributes, ColumnDeclaration, ColumnKeys, Errors, IndexColumnKeys, Key, RustType,
    TableDeclaration, TableKeys, ViewKeys, parse_keys,
};

/// SQLite's keys in `#[column(...)]`.
#[derive(Clone, Debug, Default)]
pub struct Column {
    /// The storage type, if it is not left to the field's type. `json` stores
    /// `TEXT`.
    pub sql_type: Option<SQLiteType>,
    pub json: bool,
    pub is_enum: bool,
    pub autoincrement: bool,
}

/// How SQLite stores a column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Storage {
    /// The storage type, unless only the field's `DrizzleSQLiteColumn` impl
    /// knows it.
    pub sql_type: Option<SQLiteType>,
    pub rust_type: RustType,
    /// Whether the column holds a JSON document.
    pub is_json: bool,
    /// Whether `DrizzleSQLiteColumn` converts the values.
    pub has_codec: bool,
    /// The enum variant the default names. Whether the column stores its
    /// label or its discriminant is up to the enum.
    pub enum_default: Option<String>,
}

/// Why a column cannot be `NOT NULL` by an attribute.
const NOT_NULL: &str = "a column is NOT NULL unless its field is an `Option<T>`; remove `not_null`";

impl ColumnKeys for Column {
    type Storage = Storage;
    type TableKeys = Table;
    const DIALECT: Dialect = Dialect::SQLite;
    const KIND: &'static str = "SQLite column attribute";
    const KEYS: &'static [&'static str] = &[
        "autoincrement",
        "json",
        "enum",
        "integer",
        "text",
        "blob",
        "real",
        "numeric",
        "boolean",
        "any",
    ];

    fn parse_key(&mut self, key: &mut Key, _input: ParseStream<'_>) -> Result<bool> {
        match key.name() {
            "AUTOINCREMENT" => key.flag(&mut self.autoincrement)?,
            "ENUM" => key.flag(&mut self.is_enum)?,
            "JSON" => key.flag(&mut self.json)?,
            "JSONB" => return Err(key.error("`jsonb` is a PostgreSQL type; SQLite uses `json`")),
            "NOT_NULL" => return Err(key.error(NOT_NULL)),
            name => {
                let Some(sql_type) = SQLiteType::from_attribute_name(name) else {
                    return Ok(false);
                };
                if self.sql_type.replace(sql_type).is_some() {
                    return Err(key.error("a column has one SQL type"));
                }
                if name == "NUMBER" {
                    key.alias_of("NUMERIC");
                }
            }
        }
        Ok(true)
    }

    fn conflict(column: &ColumnAttributes<Self>) -> Option<&'static str> {
        let Self {
            sql_type,
            json,
            is_enum,
            autoincrement,
        } = &column.dialect;
        if *json && (sql_type.is_some() || *is_enum) {
            Some("`json` is the column's type (stored as TEXT); it takes no other")
        } else if *is_enum
            && sql_type.is_some_and(|ty| !matches!(ty, SQLiteType::Text | SQLiteType::Integer))
        {
            Some(
                "an enum is stored as TEXT (its variants' names) or INTEGER (their \
                 discriminants): `#[column(enum)]` or `#[column(integer, enum)]`",
            )
        } else if *autoincrement
            && (*json || *is_enum || sql_type.is_some_and(|ty| ty != SQLiteType::Integer))
        {
            Some(AUTOINCREMENT)
        } else {
            None
        }
    }

    fn finish(column: &mut ColumnAttributes<Self>) {
        if column.dialect.json {
            column.dialect.sql_type = Some(SQLiteType::Text);
        }
    }

    fn storage(
        column: &ColumnAttributes<Self>,
        ty: &Type,
        rust_type: impl Fn(&Type) -> RustType,
    ) -> Result<Storage> {
        let keys = &column.dialect;
        let rust_type = rust_type(ty);
        let inferred = (!keys.is_enum).then(|| rust_type.sqlite_type()).flatten();
        let sql_type = keys.sql_type.or(inferred);
        if rust_type == RustType::Uuid
            && !matches!(sql_type, Some(SQLiteType::Blob | SQLiteType::Text))
        {
            return Err(Error::new_spanned(
                ty,
                "a UUID is stored as BLOB (its 16 bytes, the default) or TEXT: \
                 `#[column(blob)]` or `#[column(text)]`",
            ));
        }
        let may_be_enum = inferred.is_none() && !keys.json;
        let is_json = keys.json || rust_type == RustType::Json;
        Ok(Storage {
            sql_type,
            rust_type,
            is_json,
            has_codec: keys.is_enum || (!is_json && rust_type.sqlite_type().is_none()),
            enum_default: column.enum_default(keys.is_enum, may_be_enum),
        })
    }

    fn check_table(table: &TableDeclaration<'_, Self>, errors: &mut Errors) {
        let Table {
            strict,
            without_rowid,
        } = table.attrs.dialect;
        let primary_keys = table.columns.iter().filter(|column| column.attrs.primary);
        let key_columns = primary_keys.count();
        let has_composite_key = key_columns > 1;
        if without_rowid && key_columns == 0 {
            errors.push(Error::new(
                table.ident.span(),
                "a `without_rowid` table needs a primary key: `#[column(primary)]`",
            ));
        }
        let mut generated = table.columns.iter().map(|column| &column.attrs.generated);
        if !table.columns.is_empty() && generated.all(Option::is_some) {
            errors.push(Error::new(
                table.ident.span(),
                "a table needs a column that is not generated",
            ));
        }
        for column in &table.columns {
            errors.ok(column.check_literal());
            let mut reject = |message: String| {
                errors.push(column.error(format!("column `{}` {message}", column.column_name)));
            };
            let sql_type = column.storage.sql_type;
            if let Some(sql_type) = sql_type {
                if strict && !sql_type.is_strict_allowed() {
                    reject(format!(
                        "is {sql_type}, which a STRICT table does not allow"
                    ));
                }
                if !strict && sql_type == SQLiteType::Any {
                    reject("is ANY, which needs a STRICT table: `#[SQLiteTable(strict)]`".into());
                }
            }
            if column.attrs.primary && column.attrs.generated.is_some() {
                reject("is generated, so it cannot be in the primary key".into());
            }
            if !column.attrs.dialect.autoincrement {
                continue;
            }
            if !column.attrs.primary || sql_type.is_some_and(|ty| ty != SQLiteType::Integer) {
                reject(format!("cannot count its rows: {AUTOINCREMENT}"));
            } else if has_composite_key {
                reject("has `autoincrement`, which a composite primary key cannot have".into());
            } else if table.attrs.primary_key_name.is_some() {
                reject(
                    "has `autoincrement`, so its own clause declares the primary key, which \
                     `primary_key(name = \"...\")` would declare for the table"
                        .into(),
                );
            } else if without_rowid {
                reject("has `autoincrement`, which a WITHOUT ROWID table does not allow".into());
            }
        }
    }
}

impl ColumnDeclaration<'_, Column> {
    /// Checks a default that is a literal. SQLite would store any value, but
    /// not one that the field can read back.
    fn check_literal(&self) -> Result<()> {
        let Storage {
            sql_type,
            rust_type,
            has_codec,
            ..
        } = self.storage;
        if self.attrs.dialect.is_enum {
            return self.check_enum_default();
        }
        let Some(sql_type) = sql_type.filter(|_| !has_codec) else {
            return Ok(());
        };
        let is_number =
            |literal: &Literal| matches!(literal, Literal::Integer(_) | Literal::Fraction(_));
        self.check_default(sql_type.to_sql_type(), |literal| {
            match (rust_type, literal) {
                (RustType::Bool, Literal::Bool(_)) => true,
                (RustType::Bool, literal) => {
                    matches!(literal, Literal::Integer(0 | 1))
                }
                (RustType::F32 | RustType::F64, literal) => is_number(literal),
                (rust_type, literal) => match (rust_type.integers(), literal) {
                    (Some(integers), Literal::Integer(value)) => integers.contains(value),
                    (Some(_), _) => false,
                    (None, literal) => match sql_type {
                        SQLiteType::Text => matches!(literal, Literal::Text(_)),
                        SQLiteType::Integer => matches!(literal, Literal::Integer(_)),
                        SQLiteType::Real => is_number(literal),
                        SQLiteType::Blob => false,
                        SQLiteType::Numeric | SQLiteType::Any => true,
                    },
                },
            }
        })
    }
}

/// What `autoincrement` needs.
const AUTOINCREMENT: &str = "`autoincrement` needs an INTEGER primary key: \
     `#[column(primary, autoincrement)]` on an integer field.\n\
     See: https://sqlite.org/autoinc.html";

/// SQLite's keys in `#[SQLiteTable(...)]`.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub strict: bool,
    pub without_rowid: bool,
}

impl TableKeys for Table {
    const DIALECT: Dialect = Dialect::SQLite;
    const KIND: &'static str = "SQLite table attribute";
    const KEYS: &'static [&'static str] = &["strict", "without_rowid"];

    fn parse_key(&mut self, key: &mut Key, _input: ParseStream<'_>) -> Result<bool> {
        match key.name() {
            "STRICT" => key.flag(&mut self.strict)?,
            "WITHOUT_ROWID" => key.flag(&mut self.without_rowid)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// `#[SQLiteView(...)]` has no keys of its own.
#[derive(Clone, Debug, Default)]
pub struct View;

impl ViewKeys for View {
    const KIND: &'static str = "SQLite view attribute";
    const KEYS: &'static [&'static str] = &[];

    fn parse_key(&mut self, _key: &mut Key, _input: ParseStream<'_>) -> Result<bool> {
        Ok(false)
    }
}

/// `#[SQLiteIndex(...)]`.
#[derive(Clone, Debug, Default)]
pub struct IndexAttributes {
    pub name: Option<String>,
    pub unique: bool,
    /// The predicate of a partial index.
    pub where_clause: Option<String>,
    /// The keys' documentation constants.
    pub markers: Vec<syn::Ident>,
}

impl Parse for IndexAttributes {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut attrs = Self::default();
        attrs.markers = parse_keys(
            input,
            "SQLite index attribute",
            &["name", "unique", "where"],
            |key, input| {
                match key.name() {
                    "NAME" => key.set(&mut attrs.name, key.string(input)?)?,
                    "UNIQUE" => key.flag(&mut attrs.unique)?,
                    "WHERE" => key.set(&mut attrs.where_clause, key.string(input)?)?,
                    _ => return Ok(false),
                }
                Ok(true)
            },
        )?;
        Ok(attrs)
    }
}

/// `#[index(...)]` on a column of a SQLite index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexColumnAttributes {
    pub ascending: Option<bool>,
    pub collate: Option<String>,
    /// The expression the index has in place of the column.
    pub expression: Option<String>,
}

impl IndexColumnAttributes {
    /// The part of the index, whose column has the name `column`.
    #[must_use]
    pub fn key_part(&self, column: String) -> IndexColumn {
        let descending = self.ascending == Some(false);
        let Some(expression) = &self.expression else {
            let column = KeyColumn {
                name: column,
                collate: self.collate.clone(),
                descending,
            };
            return column.into();
        };
        let mut sql = expression.clone();
        if let Some(collate) = &self.collate {
            // `a || b COLLATE NOCASE` is the collation of `b`.
            sql = format!(
                "{} COLLATE {}",
                parenthesize(Dialect::SQLite, &sql),
                collation_sql(collate)
            );
        }
        if descending {
            sql.push_str(" DESC");
        }
        IndexColumn::expression(sql)
    }
}

impl IndexColumnKeys for IndexColumnAttributes {
    const KEYS: &'static [&'static str] = &["asc", "desc", "collate", "expr"];

    fn key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool> {
        match key.name() {
            "ASC" => key.set(&mut self.ascending, true)?,
            "DESC" => key.set(&mut self.ascending, false)?,
            "COLLATE" => {
                let name = key.collation(input)?;
                key.set(&mut self.collate, name)?;
            }
            "EXPR" => key.set(&mut self.expression, key.string(input)?.trim().to_owned())?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn column(field: &syn::Field) -> Result<ColumnAttributes<Column>> {
        ColumnAttributes::from_field(field)
    }

    fn error(field: &syn::Field) -> String {
        column(field).unwrap_err().to_string()
    }

    #[test]
    fn attributes_of_one_field_add_up() {
        let attrs = column(&parse_quote! {
            #[column(primary)]
            #[column(integer, autoincrement, name = "id")]
            user_id: i64
        })
        .unwrap();
        assert!(attrs.primary && attrs.dialect.autoincrement);
        assert_eq!(attrs.dialect.sql_type, Some(SQLiteType::Integer));
        assert_eq!(attrs.column_name(&parse_quote!(user_id)), "id");
        let markers: Vec<_> = attrs.markers.iter().map(ToString::to_string).collect();
        assert_eq!(markers, ["PRIMARY", "INTEGER", "AUTOINCREMENT", "NAME"]);
    }

    #[test]
    fn foreign_key_options_belong_to_the_reference() {
        let attrs = column(&parse_quote! {
            #[column(on_delete = CASCADE, references = User::id, fk_name = "author")]
            author_id: i64
        })
        .unwrap();
        let reference = attrs.reference.unwrap();
        assert!(reference.table.is_ident("User"));
        assert_eq!(reference.options.on_delete, Some("CASCADE"));
        assert_eq!(reference.options.name.as_deref(), Some("author"));

        assert!(
            error(&parse_quote!(#[column(on_delete = CASCADE)] author_id: i64))
                .starts_with("`on_delete` belongs to a foreign key")
        );
    }

    #[test]
    fn conflicting_keys_are_rejected_in_any_order() {
        for (first, second, message) in [
            ("json", "blob", "`json` is the column's type"),
            ("text", "integer", "a column has one SQL type"),
            ("enum", "blob", "an enum is stored as TEXT"),
            ("text", "autoincrement", "`autoincrement` needs an INTEGER"),
            ("default = 1", "default_fn = f", "a column takes its value"),
            (
                "default = 1",
                "generated(stored, \"a\")",
                "a column takes its value",
            ),
        ] {
            for keys in [format!("{first}, {second}"), format!("{second}, {first}")] {
                let item: syn::ItemStruct =
                    syn::parse_str(&format!("struct T {{ #[column({keys})] a: i64 }}")).unwrap();
                let error = error(item.fields.iter().next().unwrap());
                assert!(error.starts_with(message), "{keys}: {error}");
            }
        }
    }

    #[test]
    fn defaults_are_sql() {
        for (value, sql) in [
            ("\"it's\"", "'it''s'"),
            ("true", "1"),
            ("CURRENT_TIMESTAMP", "CURRENT_TIMESTAMP"),
            ("(1) + (2)", "((1) + (2))"),
            ("random()", "(random())"),
        ] {
            let item: syn::ItemStruct = syn::parse_str(&format!(
                "struct T {{ #[column(default = {value})] a: i64 }}"
            ))
            .unwrap();
            let attrs = column(item.fields.iter().next().unwrap()).unwrap();
            assert_eq!(attrs.default.unwrap().sql, sql);
        }
    }

    #[test]
    fn table_constraints() {
        let attrs: super::super::TableAttributes<Table> = parse_quote! {
            strict,
            unique(name, email),
            unique(columns(a, r#type), name = "a_type"),
            check(expr = "score >= 0"),
            primary_key(name = "users_pk"),
            foreign_key(columns(a, b), references(Parent, c, d), on_delete = SET_NULL),
        };
        assert!(attrs.dialect.strict && !attrs.dialect.without_rowid);
        let columns: Vec<_> = attrs.unique[0]
            .columns
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(columns, ["name", "email"]);
        assert_eq!(attrs.unique[1].name.as_deref(), Some("a_type"));
        assert_eq!(attrs.checks[0].expr, "score >= 0");
        assert_eq!(attrs.primary_key_name.as_deref(), Some("users_pk"));
        assert!(attrs.foreign_keys[0].target.is_ident("Parent"));
        assert!(attrs.foreign_keys[0].options.sets_null());
        let markers: Vec<_> = attrs.markers.iter().map(ToString::to_string).collect();
        assert_eq!(
            markers,
            [
                "STRICT",
                "UNIQUE",
                "UNIQUE",
                "CHECK",
                "CHECK",
                "PRIMARY_KEY",
                "NAME",
                "FOREIGN_KEY",
                "FOREIGN_KEY",
                "REFERENCES",
                "ON_DELETE",
                "SET_NULL",
            ]
        );
    }
}
