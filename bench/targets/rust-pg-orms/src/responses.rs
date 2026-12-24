//! Response bodies. Every ORM decodes its rows straight into these types.

use crate::diesel_target::schema::{
    customers, employees, order_details, orders, products, suppliers,
};
use chrono::NaiveDate;
use diesel::prelude::*;
use sea_orm::FromQueryResult;
use serde::Serialize;
use sqlx::FromRow;

#[derive(Debug, Serialize, FromRow, Queryable, Selectable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
#[diesel(table_name = customers)]
pub struct CustomerResponse {
    pub id: i32,
    pub company_name: String,
    pub contact_name: String,
    pub contact_title: String,
    pub address: String,
    pub city: String,
    pub postal_code: Option<String>,
    pub region: Option<String>,
    pub country: String,
    pub phone: String,
    pub fax: Option<String>,
}

#[derive(Debug, Serialize, FromRow, Queryable, Selectable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
#[diesel(table_name = employees)]
pub struct EmployeeResponse {
    pub id: i32,
    pub last_name: String,
    pub first_name: Option<String>,
    pub title: String,
    pub title_of_courtesy: String,
    pub birth_date: NaiveDate,
    pub hire_date: NaiveDate,
    pub address: String,
    pub city: String,
    pub postal_code: String,
    pub country: String,
    pub home_phone: String,
    pub extension: i32,
    pub notes: String,
    pub recipient_id: Option<i32>,
}

#[derive(Debug, Serialize, FromRow, Queryable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
pub struct EmployeeWithRecipientResponse {
    pub id: i32,
    pub last_name: String,
    pub first_name: Option<String>,
    pub title: String,
    pub title_of_courtesy: String,
    pub birth_date: NaiveDate,
    pub hire_date: NaiveDate,
    pub address: String,
    pub city: String,
    pub postal_code: String,
    pub country: String,
    pub home_phone: String,
    pub extension: i32,
    pub notes: String,
    pub recipient_id: Option<i32>,
    pub recipient_last_name: Option<String>,
    pub recipient_first_name: Option<String>,
}

#[derive(Debug, Serialize, FromRow, Queryable, Selectable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
#[diesel(table_name = suppliers)]
pub struct SupplierResponse {
    pub id: i32,
    pub company_name: String,
    pub contact_name: String,
    pub contact_title: String,
    pub address: String,
    pub city: String,
    pub region: Option<String>,
    pub postal_code: String,
    pub country: String,
    pub phone: String,
}

#[derive(Debug, Serialize, FromRow, Queryable, Selectable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
#[diesel(table_name = products)]
pub struct ProductResponse {
    pub id: i32,
    pub name: String,
    pub qt_per_unit: String,
    pub unit_price: f64,
    pub units_in_stock: i32,
    pub units_on_order: i32,
    pub reorder_level: i32,
    pub discontinued: i32,
    pub supplier_id: i32,
}

/// SQLx decodes one flat row per join; Diesel and SeaORM return the two models.
#[derive(Debug, FromRow)]
pub struct ProductWithSupplierRow {
    pub id: i32,
    pub name: String,
    pub qt_per_unit: String,
    pub unit_price: f64,
    pub units_in_stock: i32,
    pub units_on_order: i32,
    pub reorder_level: i32,
    pub discontinued: i32,
    pub supplier_id: i32,
    pub s_id: i32,
    pub s_company_name: String,
    pub s_contact_name: String,
    pub s_contact_title: String,
    pub s_address: String,
    pub s_city: String,
    pub s_region: Option<String>,
    pub s_postal_code: String,
    pub s_country: String,
    pub s_phone: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductWithSupplierResponse {
    pub id: i32,
    pub name: String,
    pub qt_per_unit: String,
    pub unit_price: f64,
    pub units_in_stock: i32,
    pub units_on_order: i32,
    pub reorder_level: i32,
    pub discontinued: i32,
    pub supplier_id: i32,
    pub supplier: SupplierResponse,
}

impl From<(ProductResponse, SupplierResponse)> for ProductWithSupplierResponse {
    fn from((product, supplier): (ProductResponse, SupplierResponse)) -> Self {
        Self {
            id: product.id,
            name: product.name,
            qt_per_unit: product.qt_per_unit,
            unit_price: product.unit_price,
            units_in_stock: product.units_in_stock,
            units_on_order: product.units_on_order,
            reorder_level: product.reorder_level,
            discontinued: product.discontinued,
            supplier_id: product.supplier_id,
            supplier,
        }
    }
}

impl From<ProductWithSupplierRow> for ProductWithSupplierResponse {
    fn from(row: ProductWithSupplierRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            qt_per_unit: row.qt_per_unit,
            unit_price: row.unit_price,
            units_in_stock: row.units_in_stock,
            units_on_order: row.units_on_order,
            reorder_level: row.reorder_level,
            discontinued: row.discontinued,
            supplier_id: row.supplier_id,
            supplier: SupplierResponse {
                id: row.s_id,
                company_name: row.s_company_name,
                contact_name: row.s_contact_name,
                contact_title: row.s_contact_title,
                address: row.s_address,
                city: row.s_city,
                region: row.s_region,
                postal_code: row.s_postal_code,
                country: row.s_country,
                phone: row.s_phone,
            },
        }
    }
}

#[derive(Debug, Serialize, FromRow, Queryable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
pub struct OrderWithDetailsResponse {
    pub id: i32,
    pub shipped_date: Option<NaiveDate>,
    pub ship_name: String,
    pub ship_city: String,
    pub ship_country: String,
    pub products_count: i64,
    pub quantity_sum: f64,
    pub total_price: f64,
}

#[derive(Debug, Serialize, Clone, FromRow, Queryable, Selectable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
#[diesel(table_name = order_details)]
pub struct OrderDetailResponse {
    pub unit_price: f64,
    pub quantity: i32,
    pub discount: f64,
    pub order_id: i32,
    pub product_id: i32,
}

#[derive(Debug, Serialize, Clone, FromRow, Queryable, FromQueryResult)]
#[serde(rename_all = "camelCase")]
pub struct OrderDetailProductResponse {
    pub unit_price: f64,
    pub quantity: i32,
    pub discount: f64,
    pub order_id: i32,
    pub product_id: i32,
    pub product_name: String,
}

#[derive(Debug, FromRow, Queryable, Selectable, FromQueryResult)]
#[diesel(table_name = orders)]
pub struct OrderBase {
    pub id: i32,
    pub order_date: NaiveDate,
    pub required_date: NaiveDate,
    pub shipped_date: Option<NaiveDate>,
    pub ship_via: i32,
    pub freight: f64,
    pub ship_name: String,
    pub ship_city: String,
    pub ship_region: Option<String>,
    pub ship_postal_code: Option<String>,
    pub ship_country: String,
    pub customer_id: i32,
    pub employee_id: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleOrderWithDetailsResponse {
    pub id: i32,
    pub order_date: NaiveDate,
    pub required_date: NaiveDate,
    pub shipped_date: Option<NaiveDate>,
    pub ship_via: i32,
    pub freight: f64,
    pub ship_name: String,
    pub ship_city: String,
    pub ship_region: Option<String>,
    pub ship_postal_code: Option<String>,
    pub ship_country: String,
    pub customer_id: i32,
    pub employee_id: i32,
    pub details: Vec<OrderDetailResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleOrderWithDetailsAndProductsResponse {
    pub id: i32,
    pub order_date: NaiveDate,
    pub required_date: NaiveDate,
    pub shipped_date: Option<NaiveDate>,
    pub ship_via: i32,
    pub freight: f64,
    pub ship_name: String,
    pub ship_city: String,
    pub ship_region: Option<String>,
    pub ship_postal_code: Option<String>,
    pub ship_country: String,
    pub customer_id: i32,
    pub employee_id: i32,
    pub details: Vec<OrderDetailProductResponse>,
}

impl OrderBase {
    pub fn with_details(self, details: Vec<OrderDetailResponse>) -> SingleOrderWithDetailsResponse {
        SingleOrderWithDetailsResponse {
            id: self.id,
            order_date: self.order_date,
            required_date: self.required_date,
            shipped_date: self.shipped_date,
            ship_via: self.ship_via,
            freight: self.freight,
            ship_name: self.ship_name,
            ship_city: self.ship_city,
            ship_region: self.ship_region,
            ship_postal_code: self.ship_postal_code,
            ship_country: self.ship_country,
            customer_id: self.customer_id,
            employee_id: self.employee_id,
            details,
        }
    }

    pub fn with_detail_products(
        self,
        details: Vec<OrderDetailProductResponse>,
    ) -> SingleOrderWithDetailsAndProductsResponse {
        SingleOrderWithDetailsAndProductsResponse {
            id: self.id,
            order_date: self.order_date,
            required_date: self.required_date,
            shipped_date: self.shipped_date,
            ship_via: self.ship_via,
            freight: self.freight,
            ship_name: self.ship_name,
            ship_city: self.ship_city,
            ship_region: self.ship_region,
            ship_postal_code: self.ship_postal_code,
            ship_country: self.ship_country,
            customer_id: self.customer_id,
            employee_id: self.employee_id,
            details,
        }
    }
}
