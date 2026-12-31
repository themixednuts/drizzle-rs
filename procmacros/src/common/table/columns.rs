//! The impls that make a column's type an SQL expression.
//!
//! A column type takes the source it is read from as a parameter: the table
//! itself or an alias of it. These impls cover both.

use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};

use super::{FieldInfo, Table, TableDialect};
use crate::common::generators::attr_markers;
use crate::common::names::column_name;

pub fn impls<D: TableDialect>(table: &Table<D>) -> TokenStream {
    table
        .fields
        .iter()
        .map(|field| column_impls(table, field))
        .collect()
}

fn column_impls<D: TableDialect>(table: &Table<D>, field: &FieldInfo<D>) -> TokenStream {
    let table_ident = &table.ident;
    let path = table.column_type(field);
    let source = quote!(__Source: drizzle::core::ColumnSource<#table_ident>);
    let column = quote!(#path<__Source>);
    let value = D::value_type();
    let name = &field.column_name;
    let alias = format_ident!("{}Alias", table_ident);
    let base_type = &field.base_type;
    let value_type = field.value_type();
    let nullability = field.nullability();
    let marker = D::sql_type_marker(field);
    let or_null = if field.is_nullable {
        value_type.clone()
    } else {
        quote!(::core::option::Option<#value_type>)
    };
    let grouped = if field.is_sole_primary_key {
        // The other columns depend on the key (SQL:1999).
        quote!(drizzle::core::GroupedBy<
            __Source::Keyed,
            drizzle::core::Cons<Self, drizzle::core::Nil>,
        >)
    } else {
        quote!(drizzle::core::GroupedBy<
            drizzle::core::Nil,
            drizzle::core::Cons<Self, drizzle::core::Nil>,
        >)
    };
    let sql_schema = sql_schema_impl(table, field, &column, &source);
    let sql_column = sql_column_impl(field, &column, &source, &value);
    let insert_column = D::is_writable(field).then(|| {
        quote! {
            impl drizzle::core::InsertColumn<#table_ident> for #path {
                type Column = Self;
            }
            impl drizzle::core::InsertColumn<&#table_ident> for #path {
                type Column = Self;
            }
        }
    });
    let operands = operand_impls(field, &column, &source, &value);
    let arithmetic = (D::is_numeric(field) && D::codec(field).is_none())
        .then(|| arithmetic_impls(&column, &source, &value, &marker, &nullability));
    let extra = D::column_impls(table, field, &path);
    let markers = attr_markers(
        "",
        &field
            .ident
            .to_string()
            .trim_start_matches("r#")
            .to_uppercase(),
        &D::module(),
        &field.attrs.markers,
    );
    let markers = (!markers.is_empty()).then(|| quote!(impl #path { #markers }));

    quote! {
        #markers
        impl<'a, #source> ::core::default::Default for &'a #column {
            fn default() -> Self {
                &#path(::core::marker::PhantomData)
            }
        }
        #sql_schema
        #sql_column
        impl drizzle::core::ColumnOf<#table_ident> for #path {}
        impl<__Tag: drizzle::core::Tag> drizzle::core::ColumnOf<#alias<__Tag>>
            for #path<drizzle::core::AliasKey<__Tag>>
        {
        }
        impl<#source> drizzle::core::ColumnValueType for #column {
            type ValueType = #base_type;
        }
        #insert_column
        impl<#source> drizzle::core::expr::ExprSources for #column {
            type Sources = drizzle::core::Src<__Source::Source, Self>;
        }
        impl<#source> drizzle::core::ExprValueType for #column {
            type ValueType = #value_type;
            type OrNull = #or_null;
        }
        impl<#source> drizzle::core::IntoSelectTarget for #column {
            type Marker = drizzle::core::SelectCols<(Self,)>;
        }
        impl<#source> drizzle::core::expr::HasAggStatus for #column {
            type Status = drizzle::core::expr::AllScalar;
        }
        impl<#source> drizzle::core::GroupByIdentity for #column {
            type Identity = Self;
        }
        impl<'a, #source> drizzle::core::IntoGroupBy<'a, #value<'a>> for #column {
            type Grouped = #grouped;
        }
        impl<#source> drizzle::core::ColumnNames for #column {
            type Value = #value<'static>;
            const TABLE: &'static str = __Source::NAME;
            const NAME: &'static str = #name;
        }
        impl<'a, #source> drizzle::core::ToSQL<'a, #value<'a>> for #column {
            fn to_sql(&self) -> drizzle::core::SQL<'a, #value<'a>> {
                drizzle::core::SQL::column(<Self as drizzle::core::ColumnNames>::REF)
            }

            fn append_to(self, sql: &mut drizzle::core::SQL<'a, #value<'a>>) {
                sql.push_mut(<Self as drizzle::core::ColumnNames>::REF);
            }
        }
        impl<'a, #source> drizzle::core::expr::Expr<'a, #value<'a>> for #column {
            type SQLType = #marker;
            type Nullable = #nullability;
            type Aggregate = drizzle::core::expr::Scalar;
        }
        #operands
        #arithmetic
        #extra
    }
}

fn sql_schema_impl<D: TableDialect>(
    table: &Table<D>,
    field: &FieldInfo<D>,
    column: &TokenStream,
    source: &TokenStream,
) -> TokenStream {
    let value = D::value_type();
    let name = &field.column_name;
    let sql_type = D::sql_type(field);
    let definition = D::column_definition(table, field);
    let column_trait = format_ident!("{}Column", D::PREFIX);
    let module = D::module();
    let consts = D::column_consts(table, field);
    quote! {
        impl<'a, #source> drizzle::core::SQLSchema<'a, &'a str, #value<'a>> for #column {
            const NAME: &'static str = #name;
            const TYPE: &'a str = #sql_type;
            const SQL: &'static str = #definition;
        }
        impl<'a, #source> #module::traits::#column_trait<'a> for #column {
            #(#consts)*
        }
    }
}

fn sql_column_impl<D: TableDialect>(
    field: &FieldInfo<D>,
    column: &TokenStream,
    source: &TokenStream,
    value: &TokenStream,
) -> TokenStream {
    let name = &field.column_name;
    let sql_type = D::sql_type(field);
    let value_type = field.value_type();
    let is_primary = field.is_primary();
    let is_not_null = !field.is_nullable;
    let is_unique = field.is_unique();
    let has_default = D::has_default(field) || field.attrs.default_fn.is_some();
    let default_fn = match &field.attrs.default_fn {
        None => quote!(::core::option::Option::None::<fn() -> Self::Type>),
        // The function returns the declared type.
        Some(function) if D::is_json_payload(field) && field.is_nullable => quote! {
            ::core::option::Option::Some(|| (#function)().map(drizzle::core::Json))
        },
        Some(function) if D::is_json_payload(field) => {
            quote!(::core::option::Option::Some(|| drizzle::core::Json((#function)())))
        }
        Some(function) => quote!(::core::option::Option::Some(#function)),
    };
    quote! {
        impl<#source> drizzle::core::SQLColumnInfo for #column {
            fn name(&self) -> &'static str {
                #name
            }
            fn r#type(&self) -> &'static str {
                #sql_type
            }
            fn is_primary_key(&self) -> bool {
                #is_primary
            }
            fn is_not_null(&self) -> bool {
                #is_not_null
            }
            fn is_unique(&self) -> bool {
                #is_unique
            }
            fn has_default(&self) -> bool {
                #has_default
            }
            fn table(&self) -> &'static dyn drizzle::core::SQLTableInfo {
                __Source::table()
            }
        }
        impl<'a, #source> drizzle::core::SQLColumn<'a, #value<'a>> for #column {
            type Type = #value_type;

            const PRIMARY_KEY: bool = #is_primary;
            const NOT_NULL: bool = #is_not_null;
            const UNIQUE: bool = #is_unique;

            fn default_fn(&'a self) -> ::core::option::Option<impl Fn() -> Self::Type> {
                #default_fn
            }
        }
    }
}

/// Lets a column with a codec be compared with a value of its Rust type. The
/// operands of other columns are the types drizzle knows.
///
/// An enum is an expression, and those are operands already. As only the
/// compiler knows whether the type is one, the impl is then for a type that
/// nothing uses.
fn operand_impls<D: TableDialect>(
    field: &FieldInfo<D>,
    column: &TokenStream,
    source: &TokenStream,
    value: &TokenStream,
) -> TokenStream {
    let Some(codec) = D::codec(field).filter(|_| !D::is_json(field)) else {
        return TokenStream::new();
    };
    let ty = &field.base_type;
    let codec_trait = D::column_codec();
    let is_expression = quote!({ <#codec as #codec_trait>::IS_EXPRESSION });
    let operand_impl = |lifetime: TokenStream, reference: TokenStream, encoded: TokenStream| {
        let operand = quote! {
            <drizzle::core::expr::CodecOperand<#is_expression>
                as drizzle::core::expr::OperandOf<#reference #ty, #reference __NoOperand>>
        };
        quote! {
            impl<'a, #lifetime #source> drizzle::core::expr::ComparisonOperand<'a, #value<'a>, #column>
                for #operand::Operand
            {
                type SQLType = <#codec as #codec_trait>::SQLType;
                type Nullable = drizzle::core::expr::NonNull;
                type Aggregate = drizzle::core::expr::Scalar;
                type Sources = ();

                fn into_comparison_sql(self) -> drizzle::core::SQL<'a, #value<'a>> {
                    let operand = #operand::value(self);
                    let value: #value<'a> = #encoded;
                    drizzle::core::SQL::param(value)
                }
            }
        }
    };
    let owned = operand_impl(
        TokenStream::new(),
        TokenStream::new(),
        quote!(<#codec as #codec_trait>::encode_owned(operand)),
    );
    let borrowed = operand_impl(
        quote!('value,),
        quote!(&'value),
        quote!(<#codec as #codec_trait>::encode(operand).into_owned().into()),
    );
    quote! {
        const _: () = {
            enum __NoOperand {}
            #owned
            #borrowed
        };
    }
}

/// `column + 5` and the other operators of a numeric column.
fn arithmetic_impls(
    column: &TokenStream,
    source: &TokenStream,
    value: &TokenStream,
    marker: &TokenStream,
    nullability: &TokenStream,
) -> TokenStream {
    let dialect = quote!(<#value<'static> as drizzle::core::SQLParam>::DialectMarker);
    let binary = ["Add", "Sub", "Mul", "Div", "Rem"].map(|operator| {
        let method = format_ident!("{}", operator.to_lowercase());
        let operation = format_ident!("Op{operator}");
        let operator = format_ident!("{operator}");
        let build = quote! {
            drizzle::core::expr::BuildColumnArithmetic<
                #column,
                __Rhs,
                drizzle::core::expr::#operation,
                #dialect,
                #marker,
                #nullability,
            >
        };
        quote! {
            impl<__Rhs, #source> ::core::ops::#operator<__Rhs> for #column
            where
                __Rhs: ::core::marker::Copy + drizzle::core::expr::ArithmeticRhs<#dialect>,
                (): #build,
            {
                type Output = <() as #build>::Output;

                fn #method(self, rhs: __Rhs) -> Self::Output {
                    <() as #build>::build(self, rhs)
                }
            }
        }
    });
    quote! {
        impl<#source> drizzle::core::expr::ArithmeticRhs<#dialect> for #column {
            type SQLType = #marker;
            type Nullable = #nullability;
        }
        #(#binary)*
        impl<#source> ::core::ops::Neg for #column
        where
            #marker: drizzle::core::types::NegOutput,
        {
            type Output = drizzle::core::expr::ColumnNeg<
                Self,
                #dialect,
                <#marker as drizzle::core::types::NegOutput>::Output,
                #nullability,
            >;

            fn neg(self) -> Self::Output {
                drizzle::core::expr::ColumnNeg::new(self)
            }
        }
    }
}

/// [`column_name`] of `table`'s column `field`.
pub fn name_const<D: TableDialect>(table: &impl ToTokens, field: &Ident) -> TokenStream {
    column_name::<D>(&quote!(#table::#field))
}
