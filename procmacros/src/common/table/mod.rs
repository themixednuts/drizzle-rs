//! `#[SQLiteTable]`, `#[PostgresTable]` and `#[MySQLTable]`.
//!
//! The dialects share this code. What differs between them, such as column
//! types and `CREATE TABLE` syntax, comes from their [`TableDialect`].

use std::collections::HashSet;

use drizzle_migrations::attributes::{
    ColumnAttributes, ColumnDeclaration, ColumnKeys, Errors, ForeignKey, TableAttributes,
    TableDeclaration, check_columns, default_name, option_inner,
};
use drizzle_types::Dialect;
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Error, Field, Fields, Path, Result, Type, Visibility};

use super::column_types::column_type;
use super::const_sql::ConstSql;
use super::generators::{attr_markers, table_name_scope};
use super::types::rust_type;

pub mod alias;
pub mod columns;
pub mod constraints;
mod models;
pub mod table_ref;

/// What a dialect adds to the table macro.
pub trait TableDialect: Sized + 'static {
    /// `SQLite` in `SQLiteTable`, `SQLiteValue` and the other names.
    const PREFIX: &'static str;
    /// Around a name in SQL.
    const QUOTE: char = '"';
    /// Ends the name of a unique constraint that has no explicit name.
    const UNIQUE_SUFFIX: &'static str;
    /// The schema of a table that names none, as the target of a foreign key.
    const DEFAULT_SCHEMA: &'static str = "";
    /// Whether an insert can name the columns of a conflict.
    const HAS_CONFLICT_TARGETS: bool = true;

    /// The dialect's keys in `#[column(...)]`.
    type ColumnKeys: ColumnKeys;

    /// The path of the module with the dialect's types: `drizzle::sqlite`.
    fn module() -> TokenStream;
    /// The type of a bound value, without its lifetime.
    fn value_type() -> TokenStream;
    /// The type of a schema item.
    fn schema_type() -> TokenStream;
    /// The trait a type implements to be stored in a column.
    fn column_codec() -> TokenStream;
    /// The types of an insert and an update model's fields.
    fn model_values() -> [TokenStream; 2];

    /// The SQL type as a constant expression.
    fn sql_type(field: &FieldInfo<Self>) -> TokenStream;
    /// The type that stands for the SQL type in expressions.
    fn sql_type_marker(field: &FieldInfo<Self>) -> TokenStream;
    /// The type whose [`Self::column_codec`] converts the column's values,
    /// unless drizzle converts them itself.
    fn codec(field: &FieldInfo<Self>) -> Option<TokenStream>;
    /// Whether the codec's type is an SQL expression itself.
    fn is_expression(_field: &FieldInfo<Self>) -> bool {
        false
    }
    /// Whether the column has a default in the database.
    fn has_default(field: &FieldInfo<Self>) -> bool {
        field.attrs.default.is_some()
    }
    /// Whether the column holds a JSON document.
    fn is_json(field: &FieldInfo<Self>) -> bool;
    /// Whether the column is a JSON document of a type other than
    /// `serde_json::Value`, which is converted through `Json<T>`.
    fn is_json_payload(field: &FieldInfo<Self>) -> bool;
    /// Whether the column needs the `serde` feature.
    fn needs_serde(field: &FieldInfo<Self>) -> bool {
        Self::is_json(field)
    }
    fn is_numeric(field: &FieldInfo<Self>) -> bool;
    /// Whether the database numbers the rows in this column when an insert
    /// leaves it out.
    fn numbers_rows(table: &Table<Self>, field: &FieldInfo<Self>) -> bool;
    /// Whether a statement may write the column.
    fn is_writable(field: &FieldInfo<Self>) -> bool {
        field.attrs.generated.is_none()
    }
    /// What an insert and an update convert the column's value to before they
    /// bind it.
    fn model_value_types(field: &FieldInfo<Self>) -> [TokenStream; 2] {
        let base_type = &field.base_type;
        [quote!(#base_type), quote!(#base_type)]
    }
    /// The function that makes an insert value of a `Json<T>`, if the setters
    /// of the column take the `T`.
    fn json_setter(field: &FieldInfo<Self>) -> Option<TokenStream> {
        Self::is_json_payload(field)
            .then(|| quote!(drizzle::core::json::JsonColumnValue::from_json))
    }

    /// The column in `CREATE TABLE`.
    fn column_definition(table: &Table<Self>, field: &FieldInfo<Self>) -> ConstSql;
    /// The table's `CREATE TABLE` statement.
    fn create_table(table: &Table<Self>) -> ConstSql;
    /// The name of a foreign key, which may contain the target's names.
    fn foreign_key_name(table: &Table<Self>, key: &ForeignKey) -> ConstSql;
    /// The name of the primary key, where a statement can refer to it.
    fn primary_key_name(_table: &Table<Self>) -> Option<String> {
        None
    }
    /// The schema the table names or is created in.
    fn schema(_table: &Table<Self>) -> Option<String> {
        None
    }

    /// The dialect's variant of `ColumnDialect`.
    fn column_metadata(table: &Table<Self>, field: &FieldInfo<Self>) -> TokenStream;
    /// The dialect's variant of `TableDialect`.
    fn table_metadata(table: &Table<Self>) -> TokenStream;

    /// Constants of the dialect's column trait.
    fn column_consts(table: &Table<Self>, field: &FieldInfo<Self>) -> Vec<TraitConst>;
    /// Constants of the dialect's table trait.
    fn table_consts(_table: &Table<Self>) -> Vec<TraitConst> {
        Vec::new()
    }
    /// Other impls for a column, whose type is `column`.
    fn column_impls(
        _table: &Table<Self>,
        _field: &FieldInfo<Self>,
        _column: &TokenStream,
    ) -> TokenStream {
        TokenStream::new()
    }
    /// Other impls for a table.
    fn table_impls(_table: &Table<Self>) -> TokenStream {
        TokenStream::new()
    }
    /// Reads the select models from the rows of every enabled driver.
    fn row_impls(table: &Table<Self>) -> TokenStream;
    /// A closure that makes the column's value of the `RawJson` a relational
    /// query returns, unless the type's own `Deserialize` impl does.
    #[cfg(feature = "query")]
    fn json_decoder(field: &FieldInfo<Self>) -> Option<TokenStream>;
    /// Whether a relational query returns the column's value with its storage
    /// class.
    #[cfg(feature = "query")]
    fn has_storage_tag(_field: &FieldInfo<Self>) -> bool {
        false
    }
    /// How a relational query converts the column's value before it becomes
    /// JSON: a `JsonProjectionKind`.
    #[cfg(feature = "query")]
    fn json_projection(_field: &FieldInfo<Self>) -> Option<TokenStream> {
        None
    }
}

/// The keys of `D`'s table attribute.
pub type TableKeys<D> = <<D as TableDialect>::ColumnKeys as ColumnKeys>::TableKeys;

/// The dialect of the attributes `D` reads.
pub const fn dialect<D: TableDialect>() -> Dialect {
    <D::ColumnKeys as ColumnKeys>::DIALECT
}

/// `const NAME: TYPE = VALUE;` in a trait impl.
pub struct TraitConst {
    pub name: &'static str,
    pub ty: TokenStream,
    pub value: TokenStream,
}

impl TraitConst {
    pub fn flag(name: &'static str, value: bool) -> Self {
        Self {
            name,
            ty: quote!(bool),
            value: quote!(#value),
        }
    }

    #[cfg(feature = "mysql")]
    pub fn optional_text(name: &'static str, value: Option<&str>) -> Self {
        let value = option(value);
        Self {
            name,
            ty: quote!(::core::option::Option<&'static str>),
            value,
        }
    }

    /// The constant with the value `ty` has as `trait_`.
    fn forwarded(&self, ty: &TokenStream, trait_: &TokenStream) -> TokenStream {
        let Self { name, ty: kind, .. } = self;
        let name = format_ident!("{name}");
        quote!(const #name: #kind = <#ty as #trait_>::#name;)
    }
}

impl ToTokens for TraitConst {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let Self { name, ty, value } = self;
        let name = format_ident!("{name}");
        tokens.extend(quote!(const #name: #ty = #value;));
    }
}

/// `Some(value)` or `None`.
pub fn option(value: Option<impl ToTokens>) -> TokenStream {
    value.map_or_else(
        || quote!(::core::option::Option::None),
        |value| quote!(::core::option::Option::Some(#value)),
    )
}

/// A column of a table or view, read from a field.
pub struct FieldInfo<D: TableDialect> {
    pub ident: Ident,
    /// The field's type.
    pub field_type: Type,
    /// The type inside its `Option`, or the type itself.
    pub base_type: Type,
    pub column_name: String,
    pub is_nullable: bool,
    /// Whether the column is the whole primary key.
    pub is_sole_primary_key: bool,
    pub attrs: ColumnAttributes<D::ColumnKeys>,
    /// The field's doc comment.
    #[cfg(feature = "postgres")]
    pub comment: Option<String>,
    pub sql: <D::ColumnKeys as ColumnKeys>::Storage,
}

impl<D: TableDialect> FieldInfo<D> {
    /// Reads the fields of a table or view.
    ///
    /// # Errors
    ///
    /// Every error of every field.
    pub fn from_fields(fields: &Fields) -> Result<Vec<Self>> {
        let mut errors = Errors::default();
        let mut infos: Vec<Self> = fields
            .iter()
            .filter_map(|field| errors.ok(Self::from_field(field)))
            .collect();
        errors.finish()?;

        let columns: Vec<_> = infos.iter().map(Self::declaration).collect();
        check_columns(&columns)?;

        if infos.iter().filter(|field| field.is_primary()).count() == 1 {
            for field in &mut infos {
                field.is_sole_primary_key = field.is_primary();
            }
        }
        Ok(infos)
    }

    fn from_field(field: &Field) -> Result<Self> {
        let ident = field
            .ident
            .clone()
            .ok_or_else(|| Error::new(field.span(), "a column needs a named field"))?;
        let attrs = ColumnAttributes::from_field(field)?;
        let field_type = field.ty.clone();
        if let Type::Reference(reference) = option_inner(&field_type).unwrap_or(&field_type) {
            return Err(Error::new_spanned(
                reference,
                "a column needs an owned type: `String` instead of `&str`, `Vec<u8>` instead of \
                 `&[u8]`",
            ));
        }
        let base_type = option_inner(&field_type).unwrap_or(&field_type).clone();
        let sql = D::ColumnKeys::storage(&attrs, &base_type, rust_type)?;
        Ok(Self {
            column_name: attrs.column_name(&ident),
            is_nullable: option_inner(&field_type).is_some(),
            is_sole_primary_key: false,
            #[cfg(feature = "postgres")]
            comment: drizzle_migrations::attributes::doc_comment(&field.attrs),
            ident,
            field_type,
            base_type,
            attrs,
            sql,
        })
    }

    /// The column as the rules see it.
    fn declaration(&self) -> ColumnDeclaration<'_, D::ColumnKeys> {
        ColumnDeclaration {
            ident: &self.ident,
            column_name: &self.column_name,
            is_nullable: self.is_nullable,
            attrs: &self.attrs,
            storage: &self.sql,
        }
    }

    pub const fn is_primary(&self) -> bool {
        self.attrs.primary
    }

    /// Whether the column has a unique constraint. The only column of a primary
    /// key needs none.
    pub const fn is_unique(&self) -> bool {
        self.attrs.unique && !self.is_sole_primary_key
    }

    /// The type the column's values are read as.
    pub fn value_type(&self) -> TokenStream {
        let Self {
            base_type,
            field_type,
            ..
        } = self;
        match (D::is_json_payload(self), self.is_nullable) {
            (false, _) => quote!(#field_type),
            (true, false) => quote!(drizzle::core::Json<#base_type>),
            (true, true) => quote!(::core::option::Option<drizzle::core::Json<#base_type>>),
        }
    }

    /// `NonNull` or `Null`.
    pub fn nullability(&self) -> TokenStream {
        if self.is_nullable {
            quote!(drizzle::core::expr::Null)
        } else {
            quote!(drizzle::core::expr::NonNull)
        }
    }
}

/// A table, or a view, whose columns are generated the same way.
pub struct Table<D: TableDialect> {
    pub ident: Ident,
    pub vis: Visibility,
    pub name: String,
    #[cfg(any(feature = "postgres", feature = "mysql"))]
    pub comment: Option<String>,
    pub fields: Vec<FieldInfo<D>>,
    /// Of the fields, then of the table.
    pub foreign_keys: Vec<ForeignKey>,
    pub attrs: TableAttributes<TableKeys<D>>,
}

impl<D: TableDialect> Table<D> {
    /// Reads a table or view named `name`, or after its struct.
    pub fn new(
        input: &DeriveInput,
        name: Option<&String>,
        fields: &Fields,
        attrs: TableAttributes<TableKeys<D>>,
    ) -> Result<Self> {
        let fields = FieldInfo::from_fields(fields)?;
        let mut foreign_keys: Vec<ForeignKey> = fields
            .iter()
            .filter_map(|field| {
                let reference = field.attrs.reference.as_ref()?;
                Some(reference.foreign_key(&field.ident))
            })
            .collect();
        foreign_keys.extend(attrs.foreign_keys.iter().cloned());
        let table = Self {
            ident: input.ident.clone(),
            vis: input.vis.clone(),
            name: name.cloned().unwrap_or_else(|| default_name(&input.ident)),
            #[cfg(any(feature = "postgres", feature = "mysql"))]
            comment: drizzle_migrations::attributes::doc_comment(&input.attrs),
            fields,
            foreign_keys,
            attrs,
        };
        table.declaration().check_constraints()?;
        Ok(table)
    }

    /// The table as the rules see it.
    fn declaration(&self) -> TableDeclaration<'_, D::ColumnKeys> {
        TableDeclaration {
            ident: &self.ident,
            columns: self.fields.iter().map(FieldInfo::declaration).collect(),
            foreign_keys: &self.foreign_keys,
            attrs: &self.attrs,
        }
    }

    /// The columns of the given fields.
    pub fn columns<'a>(
        &'a self,
        fields: &'a [Ident],
    ) -> impl Iterator<Item = &'a FieldInfo<D>> + Clone {
        fields
            .iter()
            .filter_map(|ident| self.fields.iter().find(|field| field.ident == *ident))
    }

    /// The names of the given fields' columns.
    pub fn column_names<'a>(&'a self, fields: &'a [Ident]) -> Vec<&'a str> {
        self.columns(fields)
            .map(|field| field.column_name.as_str())
            .collect()
    }

    /// The primary key's columns.
    pub fn primary_key(&self) -> impl Iterator<Item = &FieldInfo<D>> + Clone {
        self.fields.iter().filter(|field| field.is_primary())
    }

    pub fn primary_key_names(&self) -> Vec<&str> {
        self.primary_key()
            .map(|field| field.column_name.as_str())
            .collect()
    }

    /// The type of the column a field declares.
    pub fn column_type(&self, field: &FieldInfo<D>) -> TokenStream {
        column_type(&self.ident, &field.ident)
    }

    /// The schema, unless it is the one a statement finds without its name.
    pub fn other_schema(&self) -> Option<String> {
        D::schema(self).filter(|schema| schema != D::DEFAULT_SCHEMA)
    }

    /// The other tables the foreign keys reference, each once.
    pub fn dependencies(&self) -> Vec<&Path> {
        let mut seen = HashSet::new();
        self.foreign_keys
            .iter()
            .map(|key| &key.target)
            .filter(|target| seen.insert(*target))
            .collect()
    }

    /// The columns an insert may set.
    fn writable_fields(&self) -> impl Iterator<Item = &FieldInfo<D>> {
        self.fields.iter().filter(|field| D::is_writable(field))
    }

    /// Whether an insert may leave the column out because the database has a
    /// value for it.
    fn has_database_value(&self, field: &FieldInfo<D>) -> bool {
        field.is_nullable
            || field.attrs.default.is_some()
            || field.attrs.generated.is_some()
            || D::numbers_rows(self, field)
    }

    pub fn model_ident(&self, prefix: &str) -> Ident {
        format_ident!("{prefix}{}", self.ident)
    }

    /// `item`, an inherent item called `name`, unless a column's constant has
    /// that name.
    pub fn unless_column(&self, name: &str, item: TokenStream) -> TokenStream {
        if self.fields.iter().any(|field| field.ident == name) {
            TokenStream::new()
        } else {
            item
        }
    }

    /// Rejects JSON columns without the `serde` feature.
    fn validate_json(&self) -> Result<()> {
        if cfg!(feature = "serde") {
            return Ok(());
        }
        match self.fields.iter().find(|field| D::needs_serde(field)) {
            Some(field) => Err(Error::new(
                field.ident.span(),
                "a JSON column needs drizzle's `serde` feature: \
                 `drizzle = { version = \"...\", features = [\"serde\"] }`",
            )),
            None => Ok(()),
        }
    }

    /// The struct, its columns, the models and everything else that tables
    /// and views have in common.
    pub fn columns_and_models(&self, struct_attrs: &TokenStream) -> Result<TokenStream> {
        self.validate_json()?;
        let ident = &self.ident;
        let vis = &self.vis;
        let names: Vec<_> = self.fields.iter().map(|field| &field.ident).collect();
        let types: Vec<_> = self
            .fields
            .iter()
            .map(|field| self.column_type(field))
            .collect();
        let sql_identity = self.other_schema().map_or_else(
            || self.name.clone(),
            |schema| format!("{schema}.{}", self.name),
        );
        let columns_module =
            super::column_types::generate_columns_module(ident, vis, &names, &sql_identity);
        let columns = columns::impls(self);
        let foreign_keys = constraints::foreign_keys(self);
        let models = models::models(self);
        let alias = alias::generate(self);
        let rows = D::row_impls(self);
        #[cfg(feature = "query")]
        let query = super::query::generate_query_api(self);
        #[cfg(not(feature = "query"))]
        let query = TokenStream::new();
        let select = self.model_ident("Select");
        let column_count = self.fields.len();

        Ok(quote! {
            #struct_attrs
            #[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
            #vis struct #ident {
                #(pub #names: #types,)*
            }

            impl<'a> ::core::default::Default for &'a #ident {
                fn default() -> Self {
                    const TABLE: &#ident = &#ident::new();
                    TABLE
                }
            }

            #[allow(non_upper_case_globals)]
            impl #ident {
                pub const fn new() -> Self {
                    Self {
                        #(#names: #types::new(),)*
                    }
                }
                #(pub const #names: #types = #types::new();)*
            }

            impl drizzle::core::HasSelectModel for #ident {
                type SelectModel = #select;
                const COLUMN_COUNT: usize = #column_count;
            }
            impl drizzle::core::IntoSelectTarget for #ident {
                type Marker = drizzle::core::SelectStar;
            }

            #columns_module
            #columns
            #foreign_keys
            #models
            #alias
            #rows
            #query
        })
    }

    /// The `TableRef` a statement names the table by, without the schema it is
    /// found in anyway.
    fn statement_ref(&self) -> TokenStream {
        let ident = &self.ident;
        let table_ref = quote!(<#ident as drizzle::core::DrizzleTable>::TABLE_REF);
        if D::schema(self).is_none() || self.other_schema().is_some() {
            return table_ref;
        }
        quote! {
            drizzle::core::TableRef { schema: ::core::option::Option::None, ..#table_ref }
        }
    }

    /// `ToSQL` and `SQLTable`, which tables and views implement alike.
    pub fn sql_table_impls(&self) -> TokenStream {
        let ident = &self.ident;
        let value = D::value_type();
        let schema_type = D::schema_type();
        let [select, insert, update] =
            ["Select", "Insert", "Update"].map(|prefix| self.model_ident(prefix));
        let alias = format_ident!("{}Alias", ident);
        let table_trait = format_ident!("{}Table", D::PREFIX);
        let module = D::module();
        let consts = D::table_consts(self);
        let table_ref = self.statement_ref();
        quote! {
            impl<'a> drizzle::core::SQLTable<'a, #schema_type, #value<'a>> for #ident {
                type Select = #select;
                type Insert<__State> = #insert<'a, __State>;
                type Update = #update<'a, drizzle::core::NonEmpty>;
                type Aliased<__Name: drizzle::core::Tag> = #alias<__Name>;

                fn alias<__Name: drizzle::core::Tag>() -> Self::Aliased<__Name> {
                    #alias::new()
                }
            }
            impl<'a> #module::traits::#table_trait<'a> for #ident {
                #(#consts)*
            }
            impl<'a> drizzle::core::ToSQL<'a, #value<'a>> for #ident {
                fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                    drizzle::core::SQL::table(#table_ref)
                }
            }
            impl<'a> drizzle::core::SQLTableInfo for &'a #ident {
                fn name(&self) -> &'static str {
                    <#ident as drizzle::core::SQLTableInfo>::name(*self)
                }
                fn schema(&self) -> ::core::option::Option<&'static str> {
                    <#ident as drizzle::core::SQLTableInfo>::schema(*self)
                }
                fn qualified_name(&self) -> drizzle::core::alloc::borrow::Cow<'static, str> {
                    <#ident as drizzle::core::SQLTableInfo>::qualified_name(*self)
                }
            }
        }
    }
}

/// Expands the table attribute.
pub fn expand<D: TableDialect>(
    input: &DeriveInput,
    attrs: TableAttributes<TableKeys<D>>,
) -> Result<TokenStream> {
    let macro_name = format!("{}Table", D::PREFIX);
    let struct_attrs = struct_attrs(input, &macro_name)?;
    let name = attrs.name.clone();
    let table = Table::<D>::new(
        input,
        name.as_ref(),
        named_fields(input, &macro_name)?,
        attrs,
    )?;
    table.declaration().check_dialect()?;

    let ident = &table.ident;
    let name = &table.name;
    let schema_type = D::schema_type();
    let value = D::value_type();
    let common = table.columns_and_models(&struct_attrs)?;
    let sql_table_impls = table.sql_table_impls();
    let drizzle_table_impl = table_ref::table_impl(&table);
    let constraints = constraints::table_impls(&table);
    let insert_select = insert_select_impls(&table);
    let create_table = D::create_table(&table);
    let name_scope = table_name_scope(ident);
    let table_impls = D::table_impls(&table);
    let ddl_sql = table.unless_column(
        "ddl_sql",
        quote! {
            /// The table's `CREATE TABLE` statement.
            #[must_use]
            pub const fn ddl_sql() -> &'static str {
                <Self as drizzle::core::SQLSchema<'_, #schema_type, #value<'_>>>::SQL
            }
        },
    );
    let markers = attr_markers("TABLE_", ident, &D::module(), &table.attrs.markers);

    Ok(quote! {
        #markers
        #common

        impl #ident {
            /// The table's name in the database.
            pub const TABLE_NAME: &'static str = #name;

            #ddl_sql
        }

        impl<'a> drizzle::core::SQLSchema<'a, #schema_type, #value<'a>> for #ident {
            const NAME: &'static str = #name;
            const TYPE: #schema_type =
                #schema_type::Table(&<#ident as drizzle::core::DrizzleTable>::TABLE_REF);
            const SQL: &'static str = #create_table;
            const NAME_SCOPE: ::core::option::Option<(&'static str, &'static str)> = #name_scope;
        }
        impl drizzle::core::SchemaItemTables for #ident {
            type Tables = drizzle::core::Cons<#ident, drizzle::core::Nil>;
            const TABLE_REF_CONST: ::core::option::Option<&'static drizzle::core::TableRef> =
                ::core::option::Option::Some(&<#ident as drizzle::core::DrizzleTable>::TABLE_REF);
        }
        #sql_table_impls
        #drizzle_table_impl
        #constraints
        #insert_select
        #table_impls
    })
}

/// Lets `INSERT ... SELECT` check its columns.
fn insert_select_impls<D: TableDialect>(table: &Table<D>) -> TokenStream {
    let ident = &table.ident;
    let list = |fields: &mut dyn Iterator<Item = &FieldInfo<D>>| {
        let columns: Vec<_> = fields.map(|field| table.column_type(field)).collect();
        super::driver_row::column_list(&columns)
    };
    let columns = list(&mut table.writable_fields());
    let required = list(
        &mut table
            .writable_fields()
            .filter(|field| !table.has_database_value(field)),
    );
    let names = table.writable_fields().map(|field| &field.column_name);
    let all_columns = table
        .fields
        .iter()
        .all(D::is_writable)
        .then(|| quote!(impl drizzle::core::InsertSelectAllColumns for #ident {}));
    quote! {
        impl drizzle::core::InsertSelectTable for #ident {
            type Columns = #columns;
            type RequiredColumns = #required;

            const INSERT_COLUMNS: &'static [&'static str] = &[#(#names),*];
        }
        #all_columns
    }
}

/// The named fields of a struct with the attribute `macro_name`.
pub fn named_fields<'a>(input: &'a DeriveInput, macro_name: &str) -> Result<&'a Fields> {
    match &input.data {
        Data::Struct(data) if matches!(data.fields, Fields::Named(_)) => Ok(&data.fields),
        _ => Err(Error::new(
            input.ident.span(),
            format!("#[{macro_name}] needs a struct with named fields"),
        )),
    }
}

/// The struct's other attributes, which stay on it: doc comments, `cfg`,
/// lint levels and other attribute macros.
pub fn struct_attrs(input: &DeriveInput, macro_name: &str) -> Result<TokenStream> {
    if let Some(param) = input.generics.params.first() {
        return Err(Error::new(
            param.span(),
            format!("#[{macro_name}] takes a struct without generic parameters"),
        ));
    }
    if let Some(derive) = input
        .attrs
        .iter()
        .find(|attr| attr.path().is_ident("derive"))
    {
        return Err(Error::new(
            derive.span(),
            format!(
                "#[{macro_name}] derives Default, Clone, Copy, Debug, PartialEq, Eq, Hash, \
                 PartialOrd and Ord on the table itself; remove this derive"
            ),
        ));
    }
    let attrs = &input.attrs;
    Ok(quote!(#(#attrs)*))
}
