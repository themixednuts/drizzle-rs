//! Turns attributes into the parser's plain data.
//!
//! [`crate::attributes`] reads them, as it does for the macros. A mistake that
//! the macros would report becomes an error here, and the entity keeps what
//! can be known without the attribute.

use std::collections::HashSet;

use drizzle_types::Dialect;
use drizzle_types::mysql::MySQLType;
use drizzle_types::mysql::ddl::{InlineEnum, InlineType};
use drizzle_types::postgres::PostgreSQLType;
use proc_macro2::{TokenStream, TokenTree};
use syn::parse::Parse;
use syn::spanned::Spanned;
use syn::{Attribute, Field, Fields, Ident, ItemStruct, Meta, Result, Type};

use super::names::path_text;
use super::types::{
    CheckSpec, ColumnSpec, ForeignKeySpec, IndexColumnSpec, IndexSpec, ParsedField, TableSpec,
    UniqueSpec, entity_key,
};
use crate::attributes::{
    ColumnAttributes, ColumnDeclaration, ColumnKeys, ForeignKey, IndexColumnKeys, RustType,
    TableAttributes, TableDeclaration, TableKeys, ViewAttributes, ViewKeys, ViewSelect,
    check_columns, default_name, doc_comment, index_columns, index_name, mysql, option_inner,
    postgres, sqlite,
};

/// What the parser has to say about the schema.
#[derive(Default)]
pub(super) struct Diags {
    pub(super) warnings: Vec<String>,
    pub(super) errors: Vec<String>,
    /// The keys of the items behind a `#[cfg(...)]` that the parser could not
    /// decide.
    pub(super) gated: HashSet<String>,
}

impl Diags {
    pub(super) fn is_gated(&self, dialect: Dialect, path: &str) -> bool {
        self.gated.contains(&entity_key(dialect, path))
    }

    /// The result's value; an error of `item` is noted.
    pub(super) fn ok<T>(&mut self, item: &str, result: Result<T>) -> Option<T> {
        let errors = match result {
            Ok(value) => return Some(value),
            Err(errors) => errors,
        };
        let errors = errors.into_iter().map(|error| format!("{item}: {error}"));
        self.errors.extend(errors);
        None
    }

    fn read<T: Parse + Default>(&mut self, item: &str, attr: &Attribute) -> T {
        self.ok(item, read(attr)).unwrap_or_default()
    }
}

/// Reads the keys of an attribute macro; `#[SQLiteTable]` has none.
fn read<T: Parse>(attr: &Attribute) -> Result<T> {
    match &attr.meta {
        Meta::Path(_) => syn::parse2(TokenStream::new()),
        _ => attr.parse_args(),
    }
}

/// The text of `value` in `source`.
pub(super) fn source_text(source: &str, value: &impl Spanned) -> String {
    let range = value.span().byte_range();
    source.get(range).unwrap_or_default().to_owned()
}

/// The `key = value` pairs of the attributes, with the text of each value.
fn named_values<'a>(
    source: &str,
    attrs: impl IntoIterator<Item = &'a Attribute>,
) -> Vec<(String, String)> {
    let mut values = Vec::new();
    for attr in attrs {
        let Meta::List(list) = &attr.meta else {
            continue;
        };
        let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
        let is_comma =
            |token: &TokenTree| matches!(token, TokenTree::Punct(p) if p.as_char() == ',');
        for item in tokens.split(is_comma) {
            if let [TokenTree::Ident(key), TokenTree::Punct(equals), first, ..] = item
                && equals.as_char() == '='
                && let Some(last) = item.last()
            {
                let range = first.span().byte_range().start..last.span().byte_range().end;
                let value = source.get(range).unwrap_or_default();
                values.push((key.to_string(), value.to_owned()));
            }
        }
    }
    values
}

/// A dialect's column keys, whose meaning the parser records.
pub(super) trait SchemaColumn: ColumnKeys {
    /// Adds what only this dialect's columns have.
    fn describe(attrs: ColumnAttributes<Self>, storage: Self::Storage, spec: &mut ColumnSpec);

    /// Adds what only this dialect's tables have.
    fn describe_table(keys: Self::TableKeys, spec: &mut TableSpec);
}

impl SchemaColumn for sqlite::Column {
    fn describe(attrs: ColumnAttributes<Self>, storage: sqlite::Storage, spec: &mut ColumnSpec) {
        spec.autoincrement = attrs.dialect.autoincrement;
        spec.is_enum = attrs.dialect.is_enum;
        spec.sql_type = storage
            .sql_type
            .map(|sql_type| sql_type.to_sql_type().to_owned());
        spec.default_variant = storage.enum_default;
    }

    fn describe_table(keys: sqlite::Table, spec: &mut TableSpec) {
        let sqlite::Table {
            strict,
            without_rowid,
        } = keys;
        spec.strict = strict;
        spec.without_rowid = without_rowid;
    }
}

impl SchemaColumn for postgres::Column {
    fn describe(attrs: ColumnAttributes<Self>, storage: postgres::Storage, spec: &mut ColumnSpec) {
        spec.is_enum = attrs.dialect.sql_type == Some(postgres::ColumnType::Enum);
        spec.sql_type = storage.sql_type();
        spec.is_array = storage.is_array;
        spec.is_serial = storage
            .sql_type
            .as_ref()
            .is_some_and(PostgreSQLType::is_serial);
        spec.identity = attrs.dialect.identity;
        spec.default_variant = storage.enum_default;
    }

    fn describe_table(keys: postgres::Table, spec: &mut TableSpec) {
        let postgres::Table {
            schema,
            unlogged,
            temporary,
            inherits,
            tablespace,
            rls,
        } = keys;
        spec.schema = schema;
        spec.unlogged = unlogged;
        spec.temporary = temporary;
        spec.inherits = inherits;
        spec.tablespace = tablespace;
        spec.rls = rls;
    }
}

impl SchemaColumn for mysql::Column {
    fn describe(attrs: ColumnAttributes<Self>, storage: mysql::Storage, spec: &mut ColumnSpec) {
        let keys = attrs.dialect;
        spec.is_enum = matches!(storage.sql_type, Some(MySQLType::Enum(_)));
        // A type with its own codec is stored as the column says.
        let named = mysql::Storage {
            sql_type: keys.sql_type,
            args: keys.type_args,
            rust_type: storage.rust_type,
        };
        spec.autoincrement = keys.auto_increment;
        spec.sql_type = storage.sql_type().or_else(|| named.sql_type());
        spec.default_variant = attrs
            .default
            .filter(|_| spec.is_enum)
            .and_then(|default| default.variant());
        spec.mysql_values = match storage.sql_type {
            Some(MySQLType::Set(values)) => Some(InlineType::Set(InlineEnum::new(values))),
            _ => None,
        };
        spec.charset = keys.charset;
        spec.mysql_on_update = keys.on_update;
        // A doc comment describes the Rust field.
        spec.comment = keys.comment;
    }

    fn describe_table(keys: mysql::Table, spec: &mut TableSpec) {
        let mysql::Table {
            database,
            temporary,
            engine,
            charset,
            collate,
            comment,
        } = keys;
        spec.database = database;
        spec.temporary = temporary;
        spec.engine = engine;
        spec.charset = charset;
        spec.collate = collate;
        spec.comment = comment.or(spec.comment.take());
    }
}

/// A field as its table's rules see it.
struct Column<'a, D: ColumnKeys> {
    ident: &'a Ident,
    name: String,
    is_nullable: bool,
    attrs: ColumnAttributes<D>,
    storage: D::Storage,
}

/// Reads a table struct. `None` when it has no named fields.
pub(super) fn table<D: SchemaColumn>(
    attr: &Attribute,
    item: &ItemStruct,
    source: &str,
    desc: &str,
    diags: &mut Diags,
) -> Option<(TableSpec, Vec<ParsedField>)> {
    let known_errors = diags.errors.len();
    let attrs: TableAttributes<D::TableKeys> = diags.read(desc, attr);
    let Fields::Named(fields) = &item.fields else {
        let error = format!("{desc}: table structs must have named fields");
        diags.errors.push(error);
        return None;
    };

    let mut columns: Vec<Column<'_, D>> = Vec::new();
    let mut parsed = Vec::new();
    let mut is_gated = false;
    for field in &fields.named {
        let Some(ident) = &field.ident else { continue };
        is_gated |= is_cfg_gated(&field.attrs);
        // Fields behind mutually exclusive `#[cfg(...)]` predicates the
        // parser cannot decide may share a name; the struct has only one.
        if columns.iter().any(|column| column.ident == ident) {
            diags.warnings.push(format!(
                "{desc}.{ident}: more than one field is named `{ident}` (behind #[cfg] \
                 predicates the parser cannot evaluate); keeping the first"
            ));
            continue;
        }
        let (column, spec) = column::<D>(ident, field, source, &format!("{desc}.{ident}"), diags);
        parsed.push(ParsedField {
            name: ident.to_string(),
            ty: source_text(source, &field.ty),
            attrs: field_attr_texts(source, &field.attrs),
            spec,
        });
        columns.push(column);
    }

    // The rules hold for the fields the compiler keeps, which are unknown
    // when a predicate is.
    if diags.errors.len() == known_errors && !is_gated {
        let errors = check(&item.ident, &columns, &attrs).err();
        for error in errors.into_iter().flatten() {
            let at = error.span().byte_range();
            let field = columns
                .iter()
                .find(|column| column.ident.span().byte_range() == at);
            let field = field.map_or_else(String::new, |column| format!(".{}", column.ident));
            diags.errors.push(format!("{desc}{field}: {error}"));
        }
    }
    let mut spec = shared_table_spec(&attrs, item);
    D::describe_table(attrs.dialect, &mut spec);
    spec.named_values = named_values(source, [attr]);
    Some((spec, parsed))
}

/// Applies the rules that the table macro applies.
fn check<D: ColumnKeys>(
    ident: &Ident,
    columns: &[Column<'_, D>],
    attrs: &TableAttributes<D::TableKeys>,
) -> Result<()> {
    let foreign_keys = columns.iter().filter_map(|column| {
        let reference = column.attrs.reference.as_ref()?;
        Some(reference.foreign_key(column.ident))
    });
    let foreign_keys: Vec<_> = foreign_keys.chain(attrs.foreign_keys.clone()).collect();
    let table = TableDeclaration {
        ident,
        columns: columns
            .iter()
            .map(|column| ColumnDeclaration {
                ident: column.ident,
                column_name: &column.name,
                is_nullable: column.is_nullable,
                attrs: &column.attrs,
                storage: &column.storage,
            })
            .collect(),
        foreign_keys: &foreign_keys,
        attrs,
    };
    check_columns(&table.columns)?;
    table.check_constraints()?;
    table.check_dialect()
}

/// Whether the item is behind a `#[cfg(...)]` the parser could not decide.
pub(super) fn is_cfg_gated(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

fn column_attrs(field: &Field) -> impl Iterator<Item = &Attribute> {
    let attrs = field.attrs.iter();
    attrs.filter(|attr| attr.path().is_ident("column"))
}

/// Every attribute of a field as it is written, except doc comments and
/// `cfg`s, whose text would mislead [`ParsedField::has_attr`].
fn field_attr_texts(source: &str, attrs: &[Attribute]) -> Vec<String> {
    let is_other = |attr: &&Attribute| {
        let path = attr.path();
        !path.is_ident("doc") && !path.is_ident("cfg") && !path.is_ident("cfg_attr")
    };
    let attrs = attrs.iter().filter(is_other);
    attrs.map(|attr| source_text(source, attr)).collect()
}

fn shared_table_spec<D: TableKeys>(attrs: &TableAttributes<D>, item: &ItemStruct) -> TableSpec {
    let foreign_keys = attrs.foreign_keys.iter().map(foreign_key_spec);
    let uniques = attrs.unique.iter().map(|unique| UniqueSpec {
        columns: names(&unique.columns),
        name: unique.name.clone(),
        nulls_not_distinct: unique.nulls_not_distinct,
        deferrable: unique.is_deferrable(),
        initially_deferred: unique.initially_deferred,
    });
    let checks = attrs.checks.iter().map(|check| CheckSpec {
        name: check.name.clone(),
        expr: check.expr.clone(),
    });
    TableSpec {
        name: attrs
            .name
            .clone()
            .unwrap_or_else(|| default_name(&item.ident)),
        primary_key_name: attrs.primary_key_name.clone(),
        foreign_keys: foreign_keys.collect(),
        uniques: uniques.collect(),
        checks: checks.collect(),
        comment: doc_comment(&item.attrs),
        ..TableSpec::default()
    }
}

fn names(idents: &[Ident]) -> Vec<String> {
    idents.iter().map(ToString::to_string).collect()
}

fn foreign_key_spec(key: &ForeignKey) -> ForeignKeySpec {
    let options = &key.options;
    ForeignKeySpec {
        columns: names(&key.columns),
        target: path_text(&key.target),
        target_columns: names(&key.target_columns),
        name: options.name.clone(),
        on_delete: options.on_delete,
        on_update: options.on_update,
        deferrable: options.is_deferrable(),
        initially_deferred: options.initially_deferred,
    }
}

fn column<'a, D: SchemaColumn>(
    ident: &'a Ident,
    field: &Field,
    source: &str,
    desc: &str,
    diags: &mut Diags,
) -> (Column<'a, D>, ColumnSpec) {
    let ty: &Type = option_inner(&field.ty).unwrap_or(&field.ty);
    let mut attrs = diags
        .ok(desc, ColumnAttributes::<D>::from_field(field))
        .unwrap_or_default();
    let storage = D::storage(&attrs, ty, RustType::of);
    let storage = diags.ok(desc, storage).unwrap_or_else(|| {
        // The attributes name a type the field cannot have.
        attrs = ColumnAttributes::default();
        D::storage(&attrs, ty, RustType::of).unwrap_or_default()
    });
    let references = attrs.reference.as_ref();
    let references = references.map(|reference| foreign_key_spec(&reference.foreign_key(ident)));
    let mut spec = ColumnSpec {
        name: attrs.column_name(ident),
        nullable: option_inner(&field.ty).is_some(),
        primary: attrs.primary,
        unique: attrs.unique,
        default: attrs.default.as_ref().map(|default| default.sql.clone()),
        has_default_fn: attrs.default_fn.is_some(),
        generated: attrs.generated.clone(),
        check: attrs.check.clone(),
        collate: attrs.collate.clone(),
        references,
        comment: doc_comment(&field.attrs),
        named_values: named_values(source, column_attrs(field)),
        ..ColumnSpec::default()
    };
    D::describe(attrs.clone(), storage.clone(), &mut spec);
    let column = Column {
        ident,
        name: spec.name.clone(),
        is_nullable: spec.nullable,
        attrs,
        storage,
    };
    (column, spec)
}

pub(super) fn index_spec(
    attr: &Attribute,
    item: &ItemStruct,
    dialect: Dialect,
    desc: &str,
    diags: &mut Diags,
) -> IndexSpec {
    let mut spec = IndexSpec::default();
    let name = match dialect {
        Dialect::SQLite => {
            let attrs: sqlite::IndexAttributes = diags.read(desc, attr);
            spec.unique = attrs.unique;
            spec.where_clause = attrs.where_clause;
            attrs.name
        }
        Dialect::PostgreSQL => {
            let attrs: postgres::IndexAttributes = diags.read(desc, attr);
            spec.unique = attrs.unique;
            spec.where_clause = attrs.where_clause;
            spec.concurrent = attrs.concurrent;
            spec.method = attrs.method.map(str::to_owned);
            attrs.name
        }
        Dialect::MySQL => {
            let attrs: mysql::IndexAttributes = diags.read(desc, attr);
            spec.unique = attrs.unique;
            spec.mysql_using = attrs.using;
            spec.mysql_algorithm = attrs.algorithm;
            spec.mysql_lock = attrs.lock;
            attrs.name
        }
    };
    spec.name = name.unwrap_or_else(|| index_name(&item.ident, dialect));

    let Some((table, columns)) = diags.ok(desc, index_columns(&item.ident, Some(&item.fields)))
    else {
        return spec;
    };
    spec.table = path_text(&table);
    for (field, column) in columns {
        let mut column = IndexColumnSpec {
            column: column
                .path
                .segments
                .last()
                .map_or_else(String::new, |part| part.ident.to_string()),
            ..IndexColumnSpec::default()
        };
        match dialect {
            Dialect::SQLite => read_index_column(desc, field, diags, &mut column.sqlite),
            Dialect::PostgreSQL => read_index_column(desc, field, diags, &mut column.postgres),
            Dialect::MySQL => read_index_column(desc, field, diags, &mut column.mysql),
        }
        spec.columns.push(column);
    }
    spec
}

fn read_index_column<T: IndexColumnKeys>(
    desc: &str,
    field: &Field,
    diags: &mut Diags,
    options: &mut T,
) {
    if let Some(read) = diags.ok(desc, T::from_field(field)) {
        *options = read;
    }
}

/// The keys of a view attribute; its dialect's are in `dialect`.
pub(super) fn view_attributes<D: ViewKeys>(
    attr: &Attribute,
    desc: &str,
    diags: &mut Diags,
) -> ViewAttributes<D> {
    let attrs: ViewAttributes<D> = diags.read(desc, attr);
    match &attrs.select {
        Some(ViewSelect::Expr(_)) => diags.warnings.push(format!(
            "{desc}: its `definition` is an expression, which only runs in the program; \
             migrations leave the view as it is in the database"
        )),
        Some(ViewSelect::Query(_)) => diags.warnings.push(format!(
            "{desc}: its `query(...)` becomes SQL only when the program is compiled; \
             migrations leave the view as it is in the database"
        )),
        Some(ViewSelect::SQL(_)) | None => {}
    }
    attrs
}

pub(super) fn policy_attributes(
    attr: &Attribute,
    desc: &str,
    diags: &mut Diags,
) -> postgres::PolicyAttributes {
    diags.read(desc, attr)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The column that the only field of `fields` declares, and its errors.
    fn column(dialect: Dialect, field: &str) -> (ColumnSpec, String) {
        fn read<D: SchemaColumn>(source: &str, diags: &mut Diags) -> ColumnSpec {
            let item: ItemStruct = syn::parse_str(source).expect("a struct");
            let field = item.fields.iter().next().expect("a field");
            let ident = field.ident.as_ref().expect("a named field");
            super::column::<D>(ident, field, source, "T.field", diags).1
        }
        let source = &format!("struct T {{ {field} }}");
        let diags = &mut Diags::default();
        let spec = match dialect {
            Dialect::SQLite => read::<sqlite::Column>(source, diags),
            Dialect::PostgreSQL => read::<postgres::Column>(source, diags),
            Dialect::MySQL => read::<mysql::Column>(source, diags),
        };
        (spec, diags.errors.join("; "))
    }

    fn sql_type(dialect: Dialect, field: &str) -> String {
        let (spec, errors) = column(dialect, field);
        assert_eq!(errors, "", "{field}");
        let array = if spec.is_array { "[]" } else { "" };
        spec.sql_type
            .map_or_else(|| "?".to_owned(), |ty| format!("{ty}{array}"))
    }

    #[test]
    fn sqlite_types() {
        for (field, expected) in [
            ("v: i32", "INTEGER"),
            ("v: i64", "INTEGER"),
            ("v: bool", "INTEGER"),
            ("v: f64", "REAL"),
            ("v: String", "TEXT"),
            ("v: std::option::Option<String>", "TEXT"),
            ("v: Vec<u8>", "BLOB"),
            ("v: Uuid", "BLOB"),
            ("v: Option<uuid::Uuid>", "BLOB"),
            ("v: compact_str::CompactString", "TEXT"),
            ("v: bytes::Bytes", "BLOB"),
            ("v: smallvec::SmallVec<[u8; 16]>", "BLOB"),
            ("v: chrono::NaiveDateTime", "TEXT"),
            ("v: jiff::civil::DateTime", "TEXT"),
            ("v: jiff::Timestamp", "TEXT"),
            ("v: MyCustomType", "?"),
            ("#[column(text)] v: uuid::Uuid", "TEXT"),
            ("#[column(blob)] v: Digest", "BLOB"),
            ("#[column(json)] v: MyDoc", "TEXT"),
        ] {
            assert_eq!(sql_type(Dialect::SQLite, field), expected, "{field}");
        }
    }

    #[test]
    fn postgres_types() {
        for (field, expected) in [
            ("v: i16", "SMALLINT"),
            ("v: i32", "INTEGER"),
            ("v: i64", "BIGINT"),
            ("v: bool", "BOOLEAN"),
            ("v: String", "TEXT"),
            ("v: f64", "DOUBLE PRECISION"),
            ("v: Vec<u8>", "BYTEA"),
            ("v: Uuid", "UUID"),
            ("v: serde_json::Value", "JSONB"),
            ("v: compact_str::CompactString", "VARCHAR"),
            ("v: arrayvec::ArrayString<32>", "VARCHAR"),
            ("v: chrono::DateTime<chrono::Utc>", "TIMESTAMPTZ"),
            ("v: jiff::civil::Date", "DATE"),
            ("v: jiff::civil::Time", "TIME"),
            ("v: jiff::civil::DateTime", "TIMESTAMP"),
            ("v: jiff::Timestamp", "TIMESTAMPTZ"),
            ("v: Vec<String>", "TEXT[]"),
            ("v: Option<Vec<Option<i32>>>", "INTEGER[]"),
            ("#[column(serial)] v: i32", "SERIAL"),
            ("#[column(varchar(255))] v: String", "VARCHAR(255)"),
            ("#[column(varchar(64))] v: Vec<String>", "VARCHAR(64)[]"),
            (
                "#[column(timestamp(3))] v: chrono::NaiveDateTime",
                "TIMESTAMP(3)",
            ),
            (
                "#[column(timestamptz(0))] v: jiff::Timestamp",
                "TIMESTAMPTZ(0)",
            ),
            ("#[column(time(2))] v: Option<time::Time>", "TIME(2)"),
            ("#[column(time(3))] v: Vec<chrono::NaiveTime>", "TIME(3)[]"),
            ("#[column(json)] v: Vec<String>", "JSON"),
            // The parser looks for the enum once every file is read.
            ("#[column(enum)] v: OrderStatus", "?"),
        ] {
            assert_eq!(sql_type(Dialect::PostgreSQL, field), expected, "{field}");
        }
    }

    #[test]
    fn mysql_types() {
        for (field, expected) in [
            ("v: i64", "BIGINT"),
            ("#[column(int_unsigned)] v: u32", "INT UNSIGNED"),
            (
                "#[column(decimal_unsigned(20, 8))] v: String",
                "DECIMAL(20, 8) UNSIGNED",
            ),
            (
                "#[column(float_unsigned(10, 2))] v: f32",
                "FLOAT(10, 2) UNSIGNED",
            ),
            (
                "#[column(double_unsigned(10, 2))] v: f64",
                "DOUBLE(10, 2) UNSIGNED",
            ),
            ("#[column(real(10, 2))] v: f64", "REAL(10, 2)"),
            (
                "#[column(real_unsigned(10, 2))] v: f64",
                "REAL(10, 2) UNSIGNED",
            ),
            // The codec of `Slug` converts what the column says it stores.
            ("#[column(varchar(20))] v: Slug", "VARCHAR(20)"),
            ("v: Slug", "?"),
        ] {
            assert_eq!(sql_type(Dialect::MySQL, field), expected, "{field}");
        }
    }

    #[test]
    fn types_that_cannot_hold_the_field() {
        use Dialect::{MySQL, PostgreSQL, SQLite};
        for (dialect, field) in [
            (SQLite, "#[column(jsonb)] v: MyDoc"),
            (SQLite, "#[column(blob, json)] v: MyDoc"),
            (SQLite, "#[column(blob)] #[column(json)] v: MyDoc"),
            (PostgreSQL, "#[column(json, jsonb)] v: String"),
            (PostgreSQL, "#[column(serial)] v: i64"),
            (PostgreSQL, "#[column(char(8))] v: [char; 8]"),
            (
                PostgreSQL,
                "#[column(timestamp(3))] v: chrono::DateTime<chrono::Utc>",
            ),
            (
                PostgreSQL,
                "#[column(timestamp(7))] v: chrono::NaiveDateTime",
            ),
            (MySQL, "#[column(int_unsigned)] v: i32"),
            (MySQL, "#[column(int)] v: u32"),
            (MySQL, "#[column(float(25))] v: f32"),
            (MySQL, "#[column(decimal_unsigned(66))] v: String"),
            (MySQL, "#[column(float_unsigned(256, 30))] v: f32"),
            (MySQL, "#[column(double_unsigned(10, 31))] v: f64"),
            (MySQL, "#[column(real(10, 11))] v: f64"),
            (MySQL, "#[column(real(10, 2, 1))] v: f64"),
            (MySQL, "#[column(double(10))] v: f64"),
        ] {
            let (_, errors) = column(dialect, field);
            assert!(errors.starts_with("T.field: "), "{field}: {errors}");
        }
    }

    #[test]
    fn a_type_is_no_attribute() {
        let (_, errors) = column(Dialect::SQLite, "#[text] v: uuid::Uuid");
        assert!(errors.contains("write `#[column(text)]`"), "{errors}");
    }

    #[test]
    fn a_mistake_leaves_the_type_of_the_field() {
        let (spec, errors) = column(Dialect::PostgreSQL, "#[column(primary, bogus)] v: i64");
        assert!(errors.contains("bogus"), "{errors}");
        assert_eq!(spec.sql_type.as_deref(), Some("BIGINT"));
        assert_eq!(spec.name, "v");
    }

    #[test]
    fn values_are_kept_as_written() {
        let field = r#"#[column(primary, default = f("a, b", 1), NAME = "id")] v: String"#;
        let (spec, _) = column(Dialect::SQLite, field);
        let values: Vec<_> = spec
            .named_values
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            values,
            [("default", r#"f("a, b", 1)"#), ("NAME", r#""id""#)]
        );
    }

    #[test]
    fn mysql_comments_are_not_doc_comments() {
        let comment = |dialect, field| column(dialect, field).0.comment;
        let documented = "/// The Rust field.\nv: String";
        assert_eq!(comment(Dialect::MySQL, documented), None);
        assert_eq!(
            comment(Dialect::PostgreSQL, documented).as_deref(),
            Some("The Rust field.")
        );
        let commented = "/// The Rust field.\n#[column(comment = \"The column\")] v: String";
        assert_eq!(
            comment(Dialect::MySQL, commented).as_deref(),
            Some("The column")
        );
    }
}
