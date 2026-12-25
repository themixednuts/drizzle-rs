//! What MySQL adds to the table macro.

mod ddl;
pub mod rows;

use drizzle_migrations::attributes::mysql::{Column as ColumnKeys, Table as Keys};
use drizzle_migrations::attributes::{ColumnDefault, ForeignKey, RustType};
use drizzle_types::mysql::{MySQLType, canonical_default};
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use syn::Path;

use crate::common::const_sql::ConstSql;
use crate::common::table::{FieldInfo, Table, TableDialect, TraitConst, option};

pub struct MySQL;

type Info = FieldInfo<MySQL>;

impl Info {
    fn has_json(&self) -> bool {
        self.sql.sql_type == Some(MySQLType::Json)
    }

    /// Whether the column stores a `#[derive(MySQLEnum)]` type.
    fn is_enum(&self) -> bool {
        matches!(self.sql.sql_type, Some(MySQLType::Enum(_)))
    }

    /// The type whose `DrizzleMySQLColumn` impl converts the values.
    fn codec_type(&self) -> Option<TokenStream> {
        let ty = &self.base_type;
        if MySQL::is_json_payload(self) {
            Some(quote!(drizzle::core::Json<#ty>))
        } else {
            self.sql.sql_type.is_none().then(|| quote!(#ty))
        }
    }

    /// The variant that the default names, if the column stores an enum.
    fn enum_default(&self) -> Option<String> {
        self.attrs
            .default
            .as_ref()
            .filter(|_| self.is_enum())
            .and_then(ColumnDefault::variant)
    }

    /// The value after `DEFAULT`, spelled as the server reports it.
    fn default_sql(&self) -> Option<String> {
        let default = self.attrs.default.as_ref()?;
        if let Some(variant) = self.enum_default() {
            return Some(format!("'{variant}'"));
        }
        let sql_type = self.sql.sql_type();
        let sql_type = sql_type.as_deref().unwrap_or("TEXT");
        Some(canonical_default(sql_type, &default.sql))
    }

    fn is_text(&self) -> bool {
        let sql_type = self.sql.sql_type.as_ref();
        sql_type.is_some_and(MySQLType::has_character_set)
    }

    /// The character set. Text columns have their table's unless they declare
    /// one.
    fn charset<'a>(&'a self, table: &'a Table<MySQL>) -> Option<&'a str> {
        let of_table = table.attrs.dialect.charset.as_deref();
        let own = self.attrs.dialect.charset.as_deref();
        own.or(of_table.filter(|_| self.is_text()))
    }

    fn collation<'a>(&'a self, table: &'a Table<MySQL>) -> Option<&'a str> {
        let of_table = table.attrs.dialect.collate.as_deref();
        let own = self.attrs.collate.as_deref();
        own.or(of_table.filter(|_| self.is_text()))
    }
}

/// The type in `drizzle::mysql::types` that stands for `sql_type`.
fn marker(sql_type: &MySQLType) -> TokenStream {
    use MySQLType as Sql;
    let name = match sql_type {
        Sql::Tinyint => "TinyInt",
        Sql::TinyintUnsigned => "TinyIntUnsigned",
        Sql::Smallint => "SmallInt",
        Sql::SmallintUnsigned => "SmallIntUnsigned",
        Sql::Mediumint => "MediumInt",
        Sql::MediumintUnsigned => "MediumIntUnsigned",
        Sql::Bigint => "BigInt",
        Sql::BigintUnsigned => "BigIntUnsigned",
        Sql::DecimalUnsigned => "Decimal",
        Sql::FloatUnsigned => "Float",
        Sql::DoubleUnsigned | Sql::Real | Sql::RealUnsigned => "Double",
        Sql::Tinytext => "TinyText",
        Sql::Mediumtext => "MediumText",
        Sql::Longtext => "LongText",
        Sql::Tinyblob => "TinyBlob",
        Sql::Mediumblob => "MediumBlob",
        Sql::Longblob => "LongBlob",
        Sql::Datetime => "DateTime",
        Sql::Enum(_) => "Enum",
        Sql::Set(_) => "Set",
        // The others have the name of their variant.
        other => &format!("{other:?}"),
    };
    let name = Ident::new(name, Span::call_site());
    quote!(drizzle::mysql::types::#name)
}

impl TableDialect for MySQL {
    const PREFIX: &'static str = "MySQL";
    const QUOTE: char = '`';
    const UNIQUE_SUFFIX: &'static str = "_key";
    const HAS_CONFLICT_TARGETS: bool = false;

    type ColumnKeys = ColumnKeys;

    fn module() -> TokenStream {
        quote!(drizzle::mysql)
    }

    fn value_type() -> TokenStream {
        quote!(drizzle::mysql::values::MySQLValue)
    }

    fn schema_type() -> TokenStream {
        quote!(drizzle::mysql::common::MySQLSchemaType)
    }

    fn column_codec() -> TokenStream {
        quote!(drizzle::mysql::traits::DrizzleMySQLColumn)
    }

    fn model_values() -> [TokenStream; 2] {
        [
            quote!(drizzle::mysql::values::MySQLInsertValue),
            quote!(drizzle::mysql::values::MySQLUpdateValue),
        ]
    }

    fn sql_type(field: &Info) -> TokenStream {
        let ty = &field.base_type;
        if let Some(codec) = field.codec_type() {
            return quote!(<#codec as drizzle::mysql::traits::DrizzleMySQLColumn>::SQL_TYPE);
        }
        match field.sql.sql_type() {
            Some(sql_type) if !field.is_enum() => quote!(#sql_type),
            _ => quote!(<#ty as drizzle::mysql::traits::MySQLEnum>::SQL_TYPE),
        }
    }

    fn sql_type_marker(field: &Info) -> TokenStream {
        match (field.codec_type(), &field.sql.sql_type) {
            (None, Some(sql_type)) => marker(sql_type),
            (codec, _) => quote!(<#codec as drizzle::mysql::traits::DrizzleMySQLColumn>::SQLType),
        }
    }

    fn codec(field: &Info) -> Option<TokenStream> {
        field.codec_type()
    }

    fn has_default(field: &Info) -> bool {
        field.attrs.default.is_some() || field.attrs.dialect.auto_increment
    }

    fn is_json(field: &Info) -> bool {
        field.has_json()
    }

    fn needs_serde(field: &Info) -> bool {
        Self::is_json_payload(field) || field.sql.rust_type == RustType::Json
    }

    fn is_json_payload(field: &Info) -> bool {
        // A string is the document's text.
        field.has_json()
            && !matches!(
                field.sql.rust_type,
                RustType::Json | RustType::String | RustType::CompactString | RustType::ArrayString
            )
    }

    fn is_numeric(field: &Info) -> bool {
        use MySQLType as Sql;
        field.sql.sql_type.as_ref().is_some_and(|sql_type| {
            sql_type.supports_auto_increment()
                || matches!(
                    sql_type,
                    Sql::Decimal
                        | Sql::DecimalUnsigned
                        | Sql::Float
                        | Sql::FloatUnsigned
                        | Sql::Double
                        | Sql::DoubleUnsigned
                        | Sql::Real
                        | Sql::RealUnsigned
                        | Sql::Year
                )
        })
    }

    fn numbers_rows(_table: &Table<Self>, field: &Info) -> bool {
        field.attrs.dialect.auto_increment
    }

    fn column_definition(_table: &Table<Self>, field: &Info) -> ConstSql {
        ddl::column(field)
    }

    fn create_table(table: &Table<Self>) -> ConstSql {
        ddl::create_table(table)
    }

    fn foreign_key_name(table: &Table<Self>, key: &ForeignKey) -> ConstSql {
        ddl::foreign_key_name(table, key).into()
    }

    fn schema(table: &Table<Self>) -> Option<String> {
        table.attrs.dialect.database.clone()
    }

    fn column_metadata(_table: &Table<Self>, field: &Info) -> TokenStream {
        let ColumnKeys {
            auto_increment,
            charset,
            comment,
            on_update,
            ..
        } = &field.attrs.dialect;
        let default = option(field.default_sql());
        let generated = field.attrs.generated.as_ref();
        let expression = option(generated.map(|generated| &generated.expression));
        let stored = generated.is_some_and(|generated| generated.stored);
        let charset = option(charset.as_ref());
        let collate = option(field.attrs.collate.as_ref());
        let on_update = option(on_update.as_ref());
        let comment = option(comment.as_ref());
        let values = option(match &field.sql.sql_type {
            Some(MySQLType::Enum(_)) => {
                let ty = &field.base_type;
                Some(quote! {
                    drizzle::core::MySQLValues::Enum(
                        <#ty as drizzle::mysql::traits::MySQLEnum>::VARIANTS,
                    )
                })
            }
            Some(MySQLType::Set(values)) => {
                let values = values.iter().map(AsRef::<str>::as_ref);
                Some(quote!(drizzle::core::MySQLValues::Set(&[#(#values),*])))
            }
            _ => None,
        });
        quote! {
            MySQL {
                auto_increment: #auto_increment,
                default: #default,
                generated_expression: #expression,
                generated_stored: #stored,
                charset: #charset,
                collate: #collate,
                on_update: #on_update,
                comment: #comment,
                values: #values,
            }
        }
    }

    fn table_metadata(table: &Table<Self>) -> TokenStream {
        let Keys {
            database: _,
            temporary,
            engine,
            charset,
            collate,
            comment,
        } = &table.attrs.dialect;
        let engine = option(engine.as_ref());
        let charset = option(charset.as_ref());
        let collate = option(collate.as_ref());
        let comment = option(comment.as_ref().or(table.comment.as_ref()));
        quote! {
            MySQL {
                is_temporary: #temporary,
                engine: #engine,
                charset: #charset,
                collate: #collate,
                comment: #comment,
            }
        }
    }

    fn column_consts(table: &Table<Self>, field: &Info) -> Vec<TraitConst> {
        vec![
            TraitConst::flag("AUTO_INCREMENT", field.attrs.dialect.auto_increment),
            TraitConst::optional_text("CHARSET", field.charset(table)),
            TraitConst::optional_text("COLLATE", field.collation(table)),
        ]
    }

    fn column_impls(_table: &Table<Self>, field: &Info, column: &TokenStream) -> TokenStream {
        let marker = Self::sql_type_marker(field);
        let index_column = if field.sql.sql_type.is_none() {
            quote! {
                impl drizzle::mysql::traits::MySQLIndexColumn for #column
                where
                    #marker: drizzle::mysql::index::IndexType,
                {}
            }
        } else if field.sql.index_error().is_none() {
            quote!(impl drizzle::mysql::traits::MySQLIndexColumn for #column {})
        } else {
            TokenStream::new()
        };
        let type_check = type_check(field, &marker);
        let enum_default = field.enum_default().map(|variant| {
            let ty = &field.base_type;
            quote! {
                const _: () = drizzle::mysql::traits::check_enum_default::<#ty>(#variant);
            }
        });
        quote!(#index_column #type_check #enum_default)
    }

    fn table_impls(table: &Table<Self>) -> TokenStream {
        let checks = table.foreign_keys.iter().flat_map(|key| {
            let columns = table.columns(&key.columns);
            columns.zip(&key.target_columns).map(|(field, target)| {
                foreign_key_check([&table.ident, &field.ident], (&key.target, target))
            })
        });
        quote!(#(#checks)*)
    }

    fn row_impls(table: &Table<Self>) -> TokenStream {
        rows::row_impls(table)
    }

    #[cfg(feature = "query")]
    fn json_decoder(field: &Info) -> Option<TokenStream> {
        let ty = &field.base_type;
        if Self::is_json_payload(field) {
            return Some(quote! {
                |raw| {
                    drizzle::mysql::driver::decode_projected::<drizzle::core::Json<#ty>>(&raw)
                        .map(drizzle::core::Json::into_inner)
                }
            });
        }
        if field.codec_type().is_some() {
            return Some(quote!(|raw| drizzle::mysql::driver::decode_projected::<#ty>(&raw)));
        }
        Some(match projection(field) {
            Projection::TaggedHex => quote!(|raw| drizzle::mysql::driver::decode_blob::<#ty>(&raw)),
            Projection::Text => quote!(|raw| drizzle::mysql::driver::decode_text::<#ty>(&raw)),
            _ if field.sql.rust_type == RustType::Bool => {
                quote!(drizzle::core::query::decode_bool)
            }
            _ if field.sql.rust_type == RustType::CharArray => {
                quote!(|raw| drizzle::mysql::driver::decode_text::<#ty>(&raw))
            }
            _ if field.is_enum() => quote!(drizzle::core::query::decode_text::<#ty>),
            _ => return None,
        })
    }

    #[cfg(feature = "query")]
    fn json_projection(field: &Info) -> Option<TokenStream> {
        if field.codec_type().is_some() {
            let marker = Self::sql_type_marker(field);
            return Some(quote! {
                <#marker as drizzle::mysql::traits::MySQLColumnType>::JSON_PROJECTION
            });
        }
        let kind = match projection(field) {
            Projection::TaggedHex => quote!(TaggedHex),
            Projection::Text => quote!(Text),
            Projection::Unsigned => quote!(Unsigned),
            Projection::Native => return None,
        };
        Some(quote!(drizzle::core::query::JsonProjectionKind::#kind))
    }
}

/// How a relational query converts a column before it becomes JSON.
#[cfg(feature = "query")]
#[derive(Clone, Copy)]
enum Projection {
    Native,
    TaggedHex,
    Text,
    Unsigned,
}

#[cfg(feature = "query")]
fn projection(field: &Info) -> Projection {
    use MySQLType as Sql;
    match &field.sql.sql_type {
        Some(
            Sql::Binary
            | Sql::Varbinary
            | Sql::Tinyblob
            | Sql::Blob
            | Sql::Mediumblob
            | Sql::Longblob,
        ) => Projection::TaggedHex,
        Some(Sql::Bit)
            if matches!(
                field.sql.rust_type,
                RustType::Blob
                    | RustType::ByteArray
                    | RustType::ArrayVec
                    | RustType::SmallVec
                    | RustType::Bytes
            ) =>
        {
            Projection::TaggedHex
        }
        Some(Sql::Bit) => Projection::Unsigned,
        Some(
            Sql::Decimal
            | Sql::DecimalUnsigned
            | Sql::Date
            | Sql::Time
            | Sql::Datetime
            | Sql::Timestamp,
        ) => Projection::Text,
        _ => Projection::Native,
    }
}

/// Checks what only the compiler knows: that the column can store the field's
/// type, or that the type's codec uses the SQL type the field names.
fn type_check(field: &Info, marker: &TokenStream) -> TokenStream {
    let ty = &field.base_type;
    if let Some(codec) = field.codec_type() {
        let Some(named) = &field.attrs.dialect.sql_type else {
            return TokenStream::new();
        };
        let named = self::marker(named);
        return quote! {
            const _: fn() = || {
                fn stores<T: drizzle::mysql::traits::DrizzleMySQLColumn<SQLType = #named>>() {}
                stores::<#codec>();
            };
        };
    }
    quote! {
        const _: fn() = || {
            fn stores<T, Column>()
            where
                T: drizzle::core::ValueTypeForDialect<drizzle::mysql::MySQLDialect>,
                Column: drizzle::core::types::Assignable<T::SQLType>,
            {
            }
            stores::<#ty, #marker>();
        };
    }
}

/// Checks that the two columns of a foreign key have one type, which MySQL
/// requires.
fn foreign_key_check(source: [&Ident; 2], target: (&Path, &Ident)) -> TokenStream {
    let [source_table, source] = source;
    let (target_table, target) = target;
    quote! {
        const _: () = {
            const fn check<Source, Target>(_: &Source, _: &Target)
            where
                Source: drizzle::mysql::traits::MySQLColumn<'static>
                    + drizzle::core::expr::Expr<'static, drizzle::mysql::MySQLValue<'static>>,
                Target: drizzle::mysql::traits::MySQLColumn<'static>
                    + drizzle::core::expr::Expr<'static, drizzle::mysql::MySQLValue<'static>>,
                Source::SQLType: drizzle::core::References<Target::SQLType>,
            {
                assert!(
                    drizzle::mysql::traits::same_if_declared(Source::CHARSET, Target::CHARSET),
                    "the columns of a MySQL foreign key must have one character set",
                );
                assert!(
                    drizzle::mysql::traits::same_if_declared(Source::COLLATE, Target::COLLATE),
                    "the columns of a MySQL foreign key must have one collation",
                );
            }
            check(&#source_table::#source, &#target_table::#target);
        };
    }
}
