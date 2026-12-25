//! What MySQL adds to the schema attributes.

use drizzle_types::Dialect;
use drizzle_types::mysql::MySQLType;
use drizzle_types::mysql::ddl::{
    IndexAlgorithm, IndexLock, IndexMethod, ViewAlgorithm, ViewCheckOption, ViewSqlSecurity,
};
use drizzle_types::mysql::default::current_timestamp_precision;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::token::Paren;
use syn::{Error, Expr, ExprLit, Field, Lit, LitInt, LitStr, Result, Token, Type};

use super::default::{ColumnDefault, Literal, NumberRange, number};
use super::{
    ColumnAttributes, ColumnDeclaration, ColumnKeys, Errors, Key, RustType, TableDeclaration,
    TableKeys, ViewKeys, capacity, parse_keys,
};

/// MySQL's keys in `#[column(...)]`.
#[derive(Clone, Debug, Default)]
pub struct Column {
    /// The column's type, if it is not left to the field's type. An `ENUM`
    /// has no values here; its Rust type has them.
    pub sql_type: Option<MySQLType>,
    /// The type's length, precision and scale.
    pub type_args: Vec<u16>,
    pub auto_increment: bool,
    pub not_null: bool,
    serial: bool,
    pub charset: Option<String>,
    pub comment: Option<String>,
    /// `on_update = "CURRENT_TIMESTAMP"`: the value an update gives the
    /// column.
    pub on_update: Option<String>,
}

/// How MySQL stores a column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Storage {
    /// The type, unless only the field's `DrizzleMySQLColumn` impl knows it.
    /// An `ENUM` has no values here; its Rust type has them.
    pub sql_type: Option<MySQLType>,
    /// The length of `VARCHAR(n)` or the precision and scale of
    /// `DECIMAL(p, s)`.
    pub args: Vec<u16>,
    pub rust_type: RustType,
}

impl Storage {
    /// Why an index cannot cover the whole column, if it cannot.
    #[must_use]
    pub fn index_error(&self) -> Option<&'static str> {
        use MySQLType as Sql;
        match self.sql_type.as_ref()? {
            Sql::Json => Some(
                "MySQL cannot index a JSON column; index a generated column with one of its \
                 values instead",
            ),
            Sql::Tinytext
            | Sql::Text
            | Sql::Mediumtext
            | Sql::Longtext
            | Sql::Tinyblob
            | Sql::Blob
            | Sql::Mediumblob
            | Sql::Longblob => Some(
                "a MySQL key needs a column of limited length; use `varchar(n)` or \
                 `varbinary(n)`",
            ),
            _ => None,
        }
    }

    /// The spelling of the type.
    #[must_use]
    pub fn sql_type(&self) -> Option<String> {
        let sql_type = self.sql_type.as_ref()?;
        if let MySQLType::Set(values) = sql_type {
            let values: Vec<_> = values.iter().map(|value| format!("'{value}'")).collect();
            return Some(format!("SET({})", values.join(", ")));
        }
        let name = sql_type.sql();
        if self.args.is_empty() {
            return Some(name.to_owned());
        }
        let args: Vec<_> = self.args.iter().map(u16::to_string).collect();
        let args = args.join(", ");
        Some(match name.strip_suffix(" UNSIGNED") {
            Some(name) => format!("{name}({args}) UNSIGNED"),
            None => format!("{name}({args})"),
        })
    }
}

impl ColumnKeys for Column {
    type Storage = Storage;
    type TableKeys = Table;
    const DIALECT: Dialect = Dialect::MySQL;
    const KIND: &'static str = "MySQL column attribute";
    const KEYS: &'static [&'static str] = &[
        "auto_increment",
        "serial",
        "not_null",
        "charset",
        "character_set",
        "comment",
        "json",
        "enum",
        "set",
        "bigint",
        "bigint_unsigned",
        "binary",
        "bit",
        "blob",
        "bool",
        "boolean",
        "char",
        "date",
        "datetime",
        "decimal",
        "decimal_unsigned",
        "double",
        "double_unsigned",
        "float",
        "float_unsigned",
        "int",
        "int_unsigned",
        "integer",
        "integer_unsigned",
        "longblob",
        "longtext",
        "mediumblob",
        "mediumint",
        "mediumint_unsigned",
        "mediumtext",
        "numeric",
        "real",
        "real_unsigned",
        "smallint",
        "smallint_unsigned",
        "text",
        "time",
        "timestamp",
        "tinyblob",
        "tinyint",
        "tinyint_unsigned",
        "tinytext",
        "varbinary",
        "varchar",
        "year",
    ];

    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool> {
        let sql_type = match key.name() {
            "AUTO_INCREMENT" => {
                key.flag(&mut self.auto_increment)?;
                return Ok(true);
            }
            "NOT_NULL" => {
                key.flag(&mut self.not_null)?;
                return Ok(true);
            }
            "CHARSET" | "CHARACTER_SET" => {
                key.set(&mut self.charset, key.string(input)?)?;
                return Ok(true);
            }
            "COMMENT" => {
                key.set(&mut self.comment, key.string(input)?)?;
                return Ok(true);
            }
            // An identifier is the action of a foreign key instead.
            "ON_UPDATE" if input.peek(Token![=]) && input.peek2(LitStr) => {
                key.set(&mut self.on_update, key.string(input)?)?;
                return Ok(true);
            }
            "SERIAL" => {
                self.serial = true;
                MySQLType::BigintUnsigned
            }
            "ENUM" => MySQLType::Enum(Vec::new()),
            "SET" => set_type(key, input)?,
            "AUTOINCREMENT" => {
                return Err(key.error("`autoincrement` is SQLite's; MySQL uses `auto_increment`"));
            }
            "JSONB" => return Err(key.error("`jsonb` is a PostgreSQL type; MySQL uses `json`")),
            "BIGSERIAL" | "SMALLSERIAL" | "IDENTITY" => {
                return Err(key.error(format!(
                    "`{}` is PostgreSQL's; MySQL uses `auto_increment`",
                    key.lower()
                )));
            }
            name => {
                let Some(sql_type) = MySQLType::parse_attribute(name) else {
                    return Ok(false);
                };
                key.alias_of(&sql_type.sql().replace(' ', "_"));
                if input.peek(Paren) {
                    let args = key
                        .list(input)?
                        .call(Punctuated::<LitInt, Token![,]>::parse_terminated)?;
                    self.type_args = args
                        .iter()
                        .map(|arg| key.number(arg, u16::MAX))
                        .collect::<Result<_>>()?;
                }
                if let Some(message) = sql_type.validate_args(&self.type_args) {
                    return Err(key.error(message));
                }
                sql_type
            }
        };
        if self.sql_type.replace(sql_type).is_some() {
            return Err(key.error("a column has one SQL type"));
        }
        Ok(true)
    }

    fn conflict(column: &ColumnAttributes<Self>) -> Option<&'static str> {
        let Self {
            auto_increment,
            serial,
            on_update,
            ..
        } = &column.dialect;
        if *auto_increment && *serial {
            Some("`serial` includes `auto_increment`")
        } else if (*auto_increment || *serial)
            && (column.default.is_some() || column.generated.is_some())
        {
            Some("an AUTO_INCREMENT column takes no `default` or `generated`")
        } else if on_update.is_some() && column.generated.is_some() {
            Some("a generated column takes no `on_update`")
        } else {
            None
        }
    }

    /// `SERIAL` stands for `BIGINT UNSIGNED NOT NULL AUTO_INCREMENT UNIQUE`.
    fn finish(column: &mut ColumnAttributes<Self>) {
        if column.dialect.serial {
            column.unique = true;
            column.dialect.not_null = true;
            column.dialect.auto_increment = true;
        }
    }

    fn storage(
        column: &ColumnAttributes<Self>,
        ty: &Type,
        rust_type: impl Fn(&Type) -> RustType,
    ) -> Result<Storage> {
        let rust_type = rust_type(ty);
        let keys = &column.dialect;
        let (sql_type, args) = match &keys.sql_type {
            // The codec of another type decides how it is stored; the macro
            // only checks that it is stored as `named`.
            Some(named)
                if rust_type == RustType::Other
                    && !matches!(
                        named,
                        MySQLType::Json | MySQLType::Enum(_) | MySQLType::Set(_)
                    ) =>
            {
                (None, Vec::new())
            }
            Some(named) => {
                let is_same_sign = match rust_type.signedness() {
                    Some(true) => !named.is_unsigned(),
                    Some(false) => named.is_unsigned() || !named.supports_auto_increment(),
                    None => true,
                };
                if !is_same_sign {
                    return Err(Error::new_spanned(
                        ty,
                        format!(
                            "a {} column needs {} integer field",
                            named.sql(),
                            if named.is_unsigned() {
                                "an unsigned"
                            } else {
                                "a signed"
                            },
                        ),
                    ));
                }
                (Some(named.clone()), keys.type_args.clone())
            }
            None => inferred_type(ty, rust_type)?,
        };
        Ok(Storage {
            sql_type,
            args,
            rust_type,
        })
    }

    fn check_table(table: &TableDeclaration<'_, Self>, errors: &mut Errors) {
        for column in &table.columns {
            let keys = &column.attrs.dialect;
            // A type with its own codec has to name the column's.
            let sql_type = keys.sql_type.as_ref().or(column.storage.sql_type.as_ref());
            errors.ok(column.check_values());
            let mut reject = |message: &str| errors.push(column.error(message));
            if column.is_nullable && keys.not_null {
                reject("an `Option` column cannot be `not_null`");
            }
            if (keys.charset.is_some() || column.attrs.collate.is_some())
                && !sql_type.is_some_and(MySQLType::has_character_set)
            {
                reject(
                    "`charset` and `collate` need a column of a character type; a type with its \
                     own codec has to name it, as in `varchar(20)`",
                );
            }
            if keys.on_update.is_some()
                && !matches!(sql_type, Some(MySQLType::Datetime | MySQLType::Timestamp))
            {
                reject("`on_update` with a value needs a DATETIME or TIMESTAMP column");
            }
            if keys.auto_increment {
                if !sql_type.is_some_and(MySQLType::supports_auto_increment) {
                    reject("`auto_increment` needs an integer column");
                }
                if !table.is_in_key(column) {
                    reject("an `auto_increment` column must be `primary` or `unique`");
                }
                if column.is_nullable && !column.attrs.primary {
                    reject("an `auto_increment` column is never NULL: remove the `Option`");
                }
            }
            if (column.attrs.primary || column.attrs.unique)
                && let Some(message) = column.storage.index_error()
            {
                reject(message);
            }
        }
        let numbered = |column: &&ColumnDeclaration<'_, Self>| column.attrs.dialect.auto_increment;
        if let Some(second) = table.columns.iter().filter(numbered).nth(1) {
            errors.push(second.error("a table has at most one `auto_increment` column"));
        }
        for unique in &table.attrs.unique {
            for (field, column) in table.columns_of(&unique.columns) {
                if let Some(message) = column.storage.index_error() {
                    errors.push(Error::new(field.span(), message));
                }
            }
        }
        let keys = &table.attrs.dialect;
        if let (Some(charset), Some(collation)) = (&keys.charset, &keys.collate)
            && !has_charset(collation, charset)
        {
            let message = charset_error(collation, charset);
            errors.push(Error::new(table.ident.span(), message));
        }
        if table.attrs.dialect.temporary && !table.foreign_keys.is_empty() {
            errors.push(Error::new(
                table.ident.span(),
                "a temporary MySQL table cannot have foreign keys",
            ));
        }
    }
}

impl TableDeclaration<'_, Column> {
    /// Whether the primary key has `column`, or a unique constraint starts with
    /// it. InnoDB needs a key that starts with the column, which a separate
    /// index can be.
    fn is_in_key(&self, column: &ColumnDeclaration<'_, Column>) -> bool {
        let mut uniques = self.attrs.unique.iter();
        column.attrs.unique
            || column.attrs.primary
            || uniques.any(|unique| unique.columns.first() == Some(column.ident))
    }
}

impl ColumnDeclaration<'_, Column> {
    /// Checks the values that the keys give the column.
    fn check_values(&self) -> Result<()> {
        use MySQLType as Sql;
        let keys = &self.attrs.dialect;
        if let (Some(charset), Some(collation)) = (&keys.charset, &self.attrs.collate)
            && !has_charset(collation, charset)
        {
            return Err(self.error(charset_error(collation, charset)));
        }
        if self.attrs.primary
            && let Some(generated) = &self.attrs.generated
            && !generated.stored
        {
            return Err(self.error("a primary key's generated column must be `stored`"));
        }
        if matches!(keys.sql_type, Some(Sql::Enum(_))) {
            return self.check_enum_default();
        }
        let Some(sql_type) = &self.storage.sql_type else {
            return Ok(());
        };
        let args = &self.storage.args;
        if matches!(sql_type, Sql::Datetime | Sql::Timestamp) {
            let default = self.attrs.default.as_ref();
            let precision = args.first().copied().unwrap_or(0);
            let values = [
                ("default", default.map(|default| &*default.sql)),
                ("on_update", keys.on_update.as_deref()),
            ];
            for (key, value) in values {
                if value
                    .and_then(current_timestamp_precision)
                    .is_some_and(|other| other != precision)
                {
                    let now = match precision {
                        0 => "CURRENT_TIMESTAMP".to_owned(),
                        _ => format!("CURRENT_TIMESTAMP({precision})"),
                    };
                    return Err(self.error(format!(
                        "`{key}` must have the precision of the column: `{now}`"
                    )));
                }
            }
        }

        let written = default_length(self.attrs.default.as_ref());
        let name = self.storage.sql_type().unwrap_or_default();
        self.check_default(&name, |literal| {
            if matches!(literal, Literal::Fraction(fraction) if fraction.value.is_infinite()) {
                return false;
            }
            if let Some(numbers) = numbers(sql_type, args) {
                let has_number = |bytes: &[u8]| {
                    let value = bytes.iter().try_fold(0_i128, |value, byte| {
                        value.checked_mul(256)?.checked_add((*byte).into())
                    });
                    value.is_some_and(|value| numbers.contains(&Literal::Integer(value)))
                };
                return match literal {
                    // TRUE and FALSE are 1 and 0.
                    Literal::Bool(_) => true,
                    Literal::Bytes(bytes) => !bytes.is_empty() && has_number(bytes),
                    Literal::Text(text) if *sql_type == Sql::Bit => has_number(text.as_bytes()),
                    Literal::Text(text) => {
                        number(text.trim()).is_some_and(|value| numbers.contains(&value))
                    }
                    // Not even one that is rounded to 0.
                    Literal::Fraction(fraction) if sql_type.is_unsigned() => {
                        fraction.value >= 0.0 && numbers.contains(literal)
                    }
                    literal => numbers.contains(literal),
                };
            }
            let length = usize::from(args.first().copied().unwrap_or(1));
            match (sql_type, literal) {
                (Sql::Char | Sql::Varchar, Literal::Text(text)) => {
                    text.trim_end_matches(' ').chars().count() <= length
                }
                (Sql::Char | Sql::Varchar, Literal::Bytes(bytes)) => {
                    // The bytes are of a character set that is not known here.
                    bytes.trim_ascii_end().len() <= length.saturating_mul(4)
                }
                (Sql::Binary | Sql::Varbinary, Literal::Text(text)) => text.len() <= length,
                (Sql::Binary | Sql::Varbinary, Literal::Bytes(bytes)) => bytes.len() <= length,
                (Sql::Char | Sql::Varchar | Sql::Binary | Sql::Varbinary, _) => written <= length,
                (Sql::Set(_), Literal::Bytes(_)) => true,
                (Sql::Set(values), literal) => {
                    // A number stands for its text, not for the values' bits,
                    // and a negative one for nothing.
                    let text = match literal {
                        Literal::Text(text) if text.is_empty() => return true,
                        Literal::Text(text) => text.trim_end_matches(' ').to_owned(),
                        Literal::Integer(value) if *value >= 0 => value.to_string(),
                        Literal::Fraction(number) if number.value >= 0.0 => {
                            number.value.to_string()
                        }
                        Literal::Bool(value) => i32::from(*value).to_string(),
                        _ => return false,
                    };
                    let is_value = |chosen: &str| {
                        let mut values = values.iter();
                        values.any(|value| value.eq_ignore_ascii_case(chosen))
                    };
                    text.split(',').all(is_value)
                }
                _ => true,
            }
        })
    }
}

/// The numbers that a column of the type holds; `None` if it holds others
/// values.
fn numbers(sql_type: &MySQLType, args: &[u16]) -> Option<NumberRange> {
    use MySQLType as Sql;
    let bits = match sql_type {
        Sql::Tinyint | Sql::TinyintUnsigned | Sql::Boolean => 8,
        Sql::Smallint | Sql::SmallintUnsigned => 16,
        Sql::Mediumint | Sql::MediumintUnsigned => 24,
        Sql::Int | Sql::IntUnsigned => 32,
        Sql::Bigint | Sql::BigintUnsigned => 64,
        Sql::Bit => args.first().copied().unwrap_or(1),
        _ => 0,
    };
    if bits > 0 {
        let is_unsigned = sql_type.is_unsigned() || *sql_type == Sql::Bit;
        return Some(NumberRange::Integers(if is_unsigned {
            0..=(1 << bits) - 1
        } else {
            -(1 << (bits - 1))..=(1 << (bits - 1)) - 1
        }));
    }
    let max = match (sql_type, args) {
        // The digits before the point, and what rounds to them.
        (_, [digits, scale]) => digits_max(*digits, *scale),
        (Sql::Decimal | Sql::DecimalUnsigned, _) => {
            digits_max(args.first().copied().unwrap_or(10), 0)
        }
        (Sql::Float | Sql::FloatUnsigned, _) => f64::from(f32::MAX),
        _ => f64::MAX,
    };
    match sql_type {
        Sql::Decimal | Sql::Float | Sql::Double | Sql::Real => {
            Some(NumberRange::Fractions(-max..=max))
        }
        _ if sql_type.is_unsigned() => Some(NumberRange::Fractions(0.0..=max)),
        _ => None,
    }
}

/// The largest value that is rounded to a number with so many digits, `scale`
/// of them after the point.
fn digits_max(digits: u16, scale: u16) -> f64 {
    let scale = i32::from(scale);
    let end = 10_f64.powi(i32::from(digits) - scale) - 0.5 * 10_f64.powi(-scale);
    // Of more digits, an `f64` does not know the last.
    if digits > 15 { end } else { end.next_down() }
}

/// The length that the default needs as text, if it is a number.
fn default_length(default: Option<&ColumnDefault>) -> usize {
    default.map_or(0, |default| match default.literal() {
        Some(Literal::Bool(_)) => 1,
        // It is stored without its exponent, unless it only fits with one.
        Some(Literal::Fraction(fraction)) if !is_plain(&default.sql) => {
            let value = fraction.value;
            value.to_string().len().min(format!("{value:e}").len())
        }
        _ => default.sql.trim_matches(['(', ')']).len(),
    })
}

/// Whether the number has digits after its point, if any, and no exponent.
fn is_plain(number: &str) -> bool {
    !number.trim_end_matches(')').ends_with('.') && !number.contains(['e', 'E'])
}

/// Whether the character set has the collation, whose name starts with the
/// set's.
fn has_charset(collation: &str, charset: &str) -> bool {
    let set_of = |name: &str| {
        let name = name.to_ascii_lowercase();
        let set = name.split('_').next().unwrap_or_default();
        // An older name of the same set.
        if set == "utf8" { "utf8mb3" } else { set }.to_owned()
    };
    set_of(collation) == set_of(charset)
}

fn charset_error(collation: &str, charset: &str) -> String {
    format!("`{collation}` is not a collation of the character set `{charset}`")
}

/// The length of the column that stores values of `ty`.
fn length(ty: &Type) -> Result<u16> {
    let what = "a MySQL column for this type has its capacity, which must be written as a \
                number up to 65535";
    let len = capacity(ty).ok_or_else(|| Error::new_spanned(ty, what))?;
    match &len {
        Expr::Lit(ExprLit {
            lit: Lit::Int(len), ..
        }) => len.base10_parse().map_err(|_| Error::new(len.span(), what)),
        _ => Err(Error::new_spanned(&len, what)),
    }
}

/// The column type of a field that names none.
fn inferred_type(ty: &Type, rust_type: RustType) -> Result<(Option<MySQLType>, Vec<u16>)> {
    let args = match rust_type {
        RustType::Uuid => vec![16],
        RustType::ArrayString | RustType::CharArray | RustType::ArrayVec | RustType::ByteArray => {
            vec![length(ty)?]
        }
        _ => Vec::new(),
    };
    Ok((rust_type.mysql_type(), args))
}

/// Reads the `("a", "b")` of `set("a", "b")`.
fn set_type(key: &Key, input: ParseStream<'_>) -> Result<MySQLType> {
    let usage = || key.error("`set` takes its values: `set(\"a\", \"b\")`");
    if !input.peek(Paren) {
        return Err(usage());
    }
    let values = key
        .list(input)?
        .call(Punctuated::<LitStr, Token![,]>::parse_terminated)
        .map_err(|_| usage())?;
    if values.is_empty() {
        return Err(usage());
    }
    if values.len() > 64 {
        return Err(key.error("a SET has at most 64 values"));
    }
    if let Some(value) = values
        .iter()
        .find(|value| value.value().contains(['\'', '\\']))
    {
        return Err(Error::new(
            value.span(),
            "a SET value cannot contain a quote or a backslash, whose meaning depends on the \
             server's SQL mode",
        ));
    }
    for (index, value) in values.iter().enumerate() {
        let text = value.value();
        if text.contains(',') {
            let message = "a SET value cannot contain a comma, which separates the values";
            return Err(Error::new(value.span(), message));
        }
        let mut previous = values.iter().take(index);
        if previous.any(|other| other.value().eq_ignore_ascii_case(&text)) {
            let message = format!("`{text}` is already a value of this SET");
            return Err(Error::new(value.span(), message));
        }
    }
    Ok(MySQLType::set_values(values.iter().map(LitStr::value)))
}

/// MySQL's keys in `#[MySQLTable(...)]`.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub database: Option<String>,
    pub temporary: bool,
    pub engine: Option<String>,
    pub charset: Option<String>,
    pub collate: Option<String>,
    pub comment: Option<String>,
}

impl TableKeys for Table {
    const DIALECT: Dialect = Dialect::MySQL;
    const KIND: &'static str = "MySQL table attribute";
    const KEYS: &'static [&'static str] = &[
        "database",
        "schema",
        "temporary",
        "engine",
        "charset",
        "default_charset",
        "collate",
        "comment",
    ];

    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool> {
        match key.name() {
            "DATABASE" | "SCHEMA" => key.set(&mut self.database, key.string(input)?)?,
            "TEMPORARY" => key.flag(&mut self.temporary)?,
            "ENGINE" => key.set(&mut self.engine, option_word(key, input)?)?,
            "CHARSET" | "DEFAULT_CHARSET" => {
                key.set(&mut self.charset, option_word(key, input)?)?;
            }
            "COLLATE" => key.set(&mut self.collate, option_word(key, input)?)?,
            "COMMENT" => key.set(&mut self.comment, key.string(input)?)?,
            "INHERITS" | "TABLESPACE" | "UNLOGGED" | "RLS" => {
                return Err(key.error(format!("`{}` is a PostgreSQL option", key.lower())));
            }
            "STRICT" | "WITHOUT_ROWID" => {
                return Err(key.error(format!("`{}` is a SQLite option", key.lower())));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// Reads the value of a table option, which is written into the SQL as it is.
fn option_word(key: &Key, input: ParseStream<'_>) -> Result<String> {
    let value = key.string(input)?;
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(key.error(format!(
            "`{}` takes only ASCII letters, digits and underscores",
            key.lower()
        )));
    }
    Ok(value)
}

/// MySQL's keys in `#[MySQLView(...)]`.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub database: Option<String>,
    pub algorithm: Option<ViewAlgorithm>,
    pub sql_security: Option<ViewSqlSecurity>,
    pub check_option: Option<ViewCheckOption>,
}

impl ViewKeys for View {
    const KIND: &'static str = "MySQL view attribute";
    const KEYS: &'static [&'static str] = &[
        "database",
        "schema",
        "algorithm",
        "sql_security",
        "check_option",
    ];

    fn parse_key(&mut self, key: &mut Key, input: ParseStream<'_>) -> Result<bool> {
        const ALGORITHMS: [(&str, ViewAlgorithm); 3] = [
            ("undefined", ViewAlgorithm::Undefined),
            ("merge", ViewAlgorithm::Merge),
            ("temptable", ViewAlgorithm::Temptable),
        ];
        const SECURITY: [(&str, ViewSqlSecurity); 2] = [
            ("definer", ViewSqlSecurity::Definer),
            ("invoker", ViewSqlSecurity::Invoker),
        ];
        const CHECK_OPTIONS: [(&str, ViewCheckOption); 2] = [
            ("cascaded", ViewCheckOption::Cascaded),
            ("local", ViewCheckOption::Local),
        ];
        match key.name() {
            "DATABASE" | "SCHEMA" => key.set(&mut self.database, key.string(input)?)?,
            "ALGORITHM" => key.set(&mut self.algorithm, key.word(input, &ALGORITHMS)?)?,
            "SQL_SECURITY" | "SECURITY" => {
                key.alias_of("SQL_SECURITY");
                key.set(&mut self.sql_security, key.word(input, &SECURITY)?)?;
            }
            "CHECK_OPTION" | "WITH_CHECK_OPTION" => {
                key.alias_of("CHECK_OPTION");
                let check_option = if input.peek(Token![=]) {
                    key.word(input, &CHECK_OPTIONS)?
                } else {
                    ViewCheckOption::Cascaded
                };
                key.set(&mut self.check_option, check_option)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// `#[MySQLIndex(...)]`.
#[derive(Clone, Debug, Default)]
pub struct IndexAttributes {
    pub name: Option<String>,
    pub unique: bool,
    pub using: Option<IndexMethod>,
    pub algorithm: Option<IndexAlgorithm>,
    pub lock: Option<IndexLock>,
    /// The keys' documentation constants.
    pub markers: Vec<syn::Ident>,
}

impl Parse for IndexAttributes {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        const METHODS: [(&str, IndexMethod); 2] =
            [("btree", IndexMethod::Btree), ("hash", IndexMethod::Hash)];
        const ALGORITHMS: [(&str, IndexAlgorithm); 3] = [
            ("default", IndexAlgorithm::Default),
            ("inplace", IndexAlgorithm::Inplace),
            ("copy", IndexAlgorithm::Copy),
        ];
        const LOCKS: [(&str, IndexLock); 4] = [
            ("default", IndexLock::Default),
            ("none", IndexLock::None),
            ("shared", IndexLock::Shared),
            ("exclusive", IndexLock::Exclusive),
        ];
        let keys = ["name", "unique", "using", "algorithm", "lock"];
        let mut attrs = Self::default();
        attrs.markers = parse_keys(input, "MySQL index attribute", &keys, |key, input| {
            match key.name() {
                "NAME" => key.set(&mut attrs.name, key.string(input)?)?,
                "UNIQUE" => key.flag(&mut attrs.unique)?,
                "USING" => key.set(&mut attrs.using, key.word(input, &METHODS)?)?,
                "ALGORITHM" => key.set(&mut attrs.algorithm, key.word(input, &ALGORITHMS)?)?,
                "LOCK" => key.set(&mut attrs.lock, key.word(input, &LOCKS)?)?,
                "WHERE" => return Err(key.error("MySQL has no partial indexes")),
                "CONCURRENT" => {
                    return Err(key.error("`concurrent` is PostgreSQL's; MySQL uses `lock`"));
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok(attrs)
    }
}

/// `#[index(...)]` on a column of a MySQL index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexColumnAttributes {
    /// How many characters or bytes of the column the index covers.
    pub prefix: Option<u32>,
    pub ascending: Option<bool>,
    /// The expression the index has in place of the column.
    pub expression: Option<String>,
}

/// The bytes an InnoDB index can cover of a column.
const MAX_PREFIX: u32 = 3072;

impl IndexColumnAttributes {
    /// Reads every `#[index(...)]` attribute of `field`.
    ///
    /// # Errors
    ///
    /// When a key is unknown, has a wrong value or conflicts with another.
    pub fn from_field(field: &Field) -> Result<Self> {
        let mut attrs = Self::default();
        for attr in &field.attrs {
            if attr.path().is_ident("index") {
                attr.parse_args_with(|input: ParseStream<'_>| attrs.parse(input))?;
            }
        }
        Ok(attrs)
    }

    fn parse(&mut self, input: ParseStream<'_>) -> Result<()> {
        let keys = ["asc", "desc", "prefix", "expr"];
        parse_keys(input, "indexed column option", &keys, |key, input| {
            match key.name() {
                "ASC" => key.set(&mut self.ascending, true)?,
                "DESC" => key.set(&mut self.ascending, false)?,
                "PREFIX" => {
                    let length = key.value::<LitInt>(input)?;
                    let prefix = key.number(&length, MAX_PREFIX)?;
                    if prefix == 0 {
                        return Err(Error::new(
                            length.span(),
                            "the length of a prefix must be greater than zero",
                        ));
                    }
                    key.set(&mut self.prefix, prefix)?;
                }
                "EXPR" => {
                    let expression = key.string(input)?.trim().to_owned();
                    key.set(&mut self.expression, expression)?;
                }
                _ => return Ok(false),
            }
            if self.expression.is_some() && self.prefix.is_some() {
                return Err(key.error("an indexed expression has no `prefix`"));
            }
            Ok(true)
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn column(keys: &str) -> Result<ColumnAttributes<Column>> {
        let item: syn::ItemStruct =
            syn::parse_str(&format!("struct T {{ #[column({keys})] a: i64 }}")).unwrap();
        ColumnAttributes::from_field(item.fields.iter().next().unwrap())
    }

    #[test]
    fn on_update_is_a_value_or_an_action() {
        let attrs = column("on_update = \"CURRENT_TIMESTAMP\"").unwrap();
        assert_eq!(
            attrs.dialect.on_update.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );

        let attrs = column("references = User::id, on_update = CASCADE").unwrap();
        assert_eq!(attrs.dialect.on_update, None);
        assert_eq!(attrs.reference.unwrap().options.on_update, Some("CASCADE"));
    }

    #[test]
    fn serial_implies_its_parts() {
        let attrs = column("serial").unwrap();
        assert!(attrs.unique && attrs.dialect.not_null && attrs.dialect.auto_increment);
        assert_eq!(attrs.dialect.sql_type, Some(MySQLType::BigintUnsigned));
    }

    #[test]
    fn types_take_their_arguments() {
        let attrs = column("decimal_unsigned(20, 8)").unwrap();
        assert_eq!(attrs.dialect.sql_type, Some(MySQLType::DecimalUnsigned));
        assert_eq!(attrs.dialect.type_args, [20, 8]);
        let attrs = column("set(\"a\", \"b\")").unwrap();
        assert_eq!(
            attrs.dialect.sql_type,
            Some(MySQLType::set_values(["a", "b"]))
        );

        for (keys, message) in [
            ("set", "`set` takes its values: `set(\"a\", \"b\")`"),
            (
                "autoincrement",
                "`autoincrement` is SQLite's; MySQL uses `auto_increment`",
            ),
            ("text, blob", "a column has one SQL type"),
            (
                "references = User::id, on_delete = SET_DEFAULT",
                "InnoDB rejects SET DEFAULT referential actions",
            ),
            (
                "references = User::id, deferrable",
                "MySQL foreign keys are not deferrable",
            ),
        ] {
            assert_eq!(column(keys).unwrap_err().to_string(), message);
        }
    }

    #[test]
    fn arguments_come_before_unsigned() {
        let ty: Type = parse_quote!(f64);
        for (keys, sql) in [
            ("decimal_unsigned(20, 8)", "DECIMAL(20, 8) UNSIGNED"),
            ("float_unsigned(10, 2)", "FLOAT(10, 2) UNSIGNED"),
            ("double_unsigned(10, 2)", "DOUBLE(10, 2) UNSIGNED"),
            ("real(10, 2)", "REAL(10, 2)"),
            ("float", "FLOAT"),
        ] {
            let column = column(keys).unwrap();
            let storage = Column::storage(&column, &ty, |_| RustType::F64).unwrap();
            assert_eq!(storage.sql_type().as_deref(), Some(sql));
        }
    }

    #[test]
    fn view_options() {
        let attrs: super::super::ViewAttributes<View> = parse_quote! {
            definition = "SELECT 1", algorithm = "MERGE", security = "invoker", with_check_option
        };
        assert_eq!(attrs.dialect.algorithm, Some(ViewAlgorithm::Merge));
        assert_eq!(attrs.dialect.sql_security, Some(ViewSqlSecurity::Invoker));
        assert_eq!(attrs.dialect.check_option, Some(ViewCheckOption::Cascaded));
    }
}
