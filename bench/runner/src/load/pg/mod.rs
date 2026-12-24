//! PostgreSQL targets: the schema, response shapes and seeding every driver
//! shares, with one module per driver.

use super::*;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router, debug_handler};
use chrono::NaiveDate;
use drizzle::core::expr::{alias, coalesce, count, eq, sum};
use drizzle::postgres::prelude::*;

mod seed;
pub(super) mod sync_driver;
pub(super) mod tokio_driver;

pub(super) use seed::seed_database_url;

#[PostgresTable(name = "customers")]
struct Customer {
    #[column(serial, primary)]
    id: i32,
    company_name: String,
    contact_name: String,
    contact_title: String,
    address: String,
    city: String,
    postal_code: Option<String>,
    region: Option<String>,
    country: String,
    phone: String,
    fax: Option<String>,
}

#[PostgresTable(name = "employees")]
struct Employee {
    #[column(serial, primary)]
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: NaiveDate,
    hire_date: NaiveDate,
    address: String,
    city: String,
    postal_code: String,
    country: String,
    home_phone: String,
    extension: i32,
    notes: String,
    #[column(references = Employee::id)]
    recipient_id: Option<i32>,
}

#[PostgresTable(name = "orders")]
struct Order {
    #[column(serial, primary)]
    id: i32,
    order_date: NaiveDate,
    required_date: NaiveDate,
    shipped_date: Option<NaiveDate>,
    ship_via: i32,
    freight: f64,
    ship_name: String,
    ship_city: String,
    ship_region: Option<String>,
    ship_postal_code: Option<String>,
    ship_country: String,
    #[column(references = Customer::id)]
    customer_id: i32,
    #[column(references = Employee::id)]
    employee_id: i32,
}

#[PostgresTable(name = "suppliers")]
struct Supplier {
    #[column(serial, primary)]
    id: i32,
    company_name: String,
    contact_name: String,
    contact_title: String,
    address: String,
    city: String,
    region: Option<String>,
    postal_code: String,
    country: String,
    phone: String,
}

#[PostgresTable(name = "products")]
struct Product {
    #[column(serial, primary)]
    id: i32,
    name: String,
    qt_per_unit: String,
    unit_price: f64,
    units_in_stock: i32,
    units_on_order: i32,
    reorder_level: i32,
    discontinued: i32,
    #[column(references = Supplier::id)]
    supplier_id: i32,
}

#[PostgresTable(name = "order_details")]
struct Detail {
    unit_price: f64,
    quantity: i32,
    discount: f64,
    #[column(references = Order::id)]
    order_id: i32,
    #[column(references = Product::id)]
    product_id: i32,
}

#[derive(PostgresSchema)]
struct Schema {
    customer: Customer,
    employee: Employee,
    order: Order,
    supplier: Supplier,
    product: Product,
    detail: Detail,
}

// ---------------------------------------------------------------------------
// Response types (camelCase JSON)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CustomerResponse {
    id: i32,
    company_name: String,
    contact_name: String,
    contact_title: String,
    address: String,
    city: String,
    postal_code: Option<String>,
    region: Option<String>,
    country: String,
    phone: String,
    fax: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SupplierResponse {
    id: i32,
    company_name: String,
    contact_name: String,
    contact_title: String,
    address: String,
    city: String,
    region: Option<String>,
    postal_code: String,
    country: String,
    phone: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductResponse {
    id: i32,
    name: String,
    qt_per_unit: String,
    unit_price: f64,
    units_in_stock: i32,
    units_on_order: i32,
    reorder_level: i32,
    discontinued: i32,
    supplier_id: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmployeeResponse {
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: NaiveDate,
    hire_date: NaiveDate,
    address: String,
    city: String,
    postal_code: String,
    country: String,
    home_phone: String,
    extension: i32,
    notes: String,
    recipient_id: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductWithSupplierResponse {
    id: i32,
    name: String,
    qt_per_unit: String,
    unit_price: f64,
    units_in_stock: i32,
    units_on_order: i32,
    reorder_level: i32,
    discontinued: i32,
    supplier_id: i32,
    supplier: SupplierResponse,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrderWithDetailsResponse {
    id: i32,
    shipped_date: Option<NaiveDate>,
    ship_name: String,
    ship_city: String,
    ship_country: String,
    products_count: i64,
    quantity_sum: f64,
    total_price: f64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OrderDetailResponse {
    unit_price: f64,
    quantity: i32,
    discount: f64,
    order_id: i32,
    product_id: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SingleOrderWithDetailsResponse {
    id: i32,
    order_date: NaiveDate,
    required_date: NaiveDate,
    shipped_date: Option<NaiveDate>,
    ship_via: i32,
    freight: f64,
    ship_name: String,
    ship_city: String,
    ship_region: Option<String>,
    ship_postal_code: Option<String>,
    ship_country: String,
    customer_id: i32,
    employee_id: i32,
    details: Vec<OrderDetailResponse>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OrderDetailProductResponse {
    unit_price: f64,
    quantity: i32,
    discount: f64,
    order_id: i32,
    product_id: i32,
    product_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SingleOrderWithDetailsAndProductsResponse {
    id: i32,
    order_date: NaiveDate,
    required_date: NaiveDate,
    shipped_date: Option<NaiveDate>,
    ship_via: i32,
    freight: f64,
    ship_name: String,
    ship_city: String,
    ship_region: Option<String>,
    ship_postal_code: Option<String>,
    ship_country: String,
    customer_id: i32,
    employee_id: i32,
    details: Vec<OrderDetailProductResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmployeeWithRecipientResponse {
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: NaiveDate,
    hire_date: NaiveDate,
    address: String,
    city: String,
    postal_code: String,
    country: String,
    home_phone: String,
    extension: i32,
    notes: String,
    recipient_id: Option<i32>,
    recipient_last_name: Option<String>,
    recipient_first_name: Option<String>,
}

// ---------------------------------------------------------------------------
// Select-model conversions and joined-row shapes
// ---------------------------------------------------------------------------

impl From<SelectCustomer> for CustomerResponse {
    fn from(row: SelectCustomer) -> Self {
        Self {
            id: row.id,
            company_name: row.company_name,
            contact_name: row.contact_name,
            contact_title: row.contact_title,
            address: row.address,
            city: row.city,
            postal_code: row.postal_code,
            region: row.region,
            country: row.country,
            phone: row.phone,
            fax: row.fax,
        }
    }
}

impl From<SelectEmployee> for EmployeeResponse {
    fn from(row: SelectEmployee) -> Self {
        Self {
            id: row.id,
            last_name: row.last_name,
            first_name: row.first_name,
            title: row.title,
            title_of_courtesy: row.title_of_courtesy,
            birth_date: row.birth_date,
            hire_date: row.hire_date,
            address: row.address,
            city: row.city,
            postal_code: row.postal_code,
            country: row.country,
            home_phone: row.home_phone,
            extension: row.extension,
            notes: row.notes,
            recipient_id: row.recipient_id,
        }
    }
}

impl From<SelectSupplier> for SupplierResponse {
    fn from(row: SelectSupplier) -> Self {
        Self {
            id: row.id,
            company_name: row.company_name,
            contact_name: row.contact_name,
            contact_title: row.contact_title,
            address: row.address,
            city: row.city,
            region: row.region,
            postal_code: row.postal_code,
            country: row.country,
            phone: row.phone,
        }
    }
}

impl From<SelectProduct> for ProductResponse {
    fn from(row: SelectProduct) -> Self {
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
        }
    }
}

impl From<SelectDetail> for OrderDetailResponse {
    fn from(row: SelectDetail) -> Self {
        Self {
            unit_price: row.unit_price,
            quantity: row.quantity,
            discount: row.discount,
            order_id: row.order_id,
            product_id: row.product_id,
        }
    }
}

impl SingleOrderWithDetailsResponse {
    fn new(order: SelectOrder, details: Vec<OrderDetailResponse>) -> Self {
        Self {
            id: order.id,
            order_date: order.order_date,
            required_date: order.required_date,
            shipped_date: order.shipped_date,
            ship_via: order.ship_via,
            freight: order.freight,
            ship_name: order.ship_name,
            ship_city: order.ship_city,
            ship_region: order.ship_region,
            ship_postal_code: order.ship_postal_code,
            ship_country: order.ship_country,
            customer_id: order.customer_id,
            employee_id: order.employee_id,
            details,
        }
    }
}

impl SingleOrderWithDetailsAndProductsResponse {
    fn new(order: SelectOrder, details: Vec<OrderDetailProductResponse>) -> Self {
        Self {
            id: order.id,
            order_date: order.order_date,
            required_date: order.required_date,
            shipped_date: order.shipped_date,
            ship_via: order.ship_via,
            freight: order.freight,
            ship_name: order.ship_name,
            ship_city: order.ship_city,
            ship_region: order.ship_region,
            ship_postal_code: order.ship_postal_code,
            ship_country: order.ship_country,
            customer_id: order.customer_id,
            employee_id: order.employee_id,
            details,
        }
    }
}

type EmployeeWithRecipientRow = (
    i32,
    String,
    Option<String>,
    String,
    String,
    NaiveDate,
    NaiveDate,
    String,
    String,
    String,
    String,
    String,
    i32,
    String,
    Option<i32>,
    Option<String>,
    Option<String>,
);

type ProductWithSupplierRow = (
    i32,
    String,
    String,
    f64,
    i32,
    i32,
    i32,
    i32,
    i32,
    i32,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    String,
);

type OrderAggregateRow = (
    i32,
    Option<NaiveDate>,
    String,
    String,
    String,
    i64,
    i64,
    f64,
);

type DetailWithProductRow = (f64, i32, f64, i32, i32, Option<String>);

impl From<EmployeeWithRecipientRow> for EmployeeWithRecipientResponse {
    fn from(
        (
            id,
            last_name,
            first_name,
            title,
            title_of_courtesy,
            birth_date,
            hire_date,
            address,
            city,
            postal_code,
            country,
            home_phone,
            extension,
            notes,
            recipient_id,
            recipient_last_name,
            recipient_first_name,
        ): EmployeeWithRecipientRow,
    ) -> Self {
        Self {
            id,
            last_name,
            first_name,
            title,
            title_of_courtesy,
            birth_date,
            hire_date,
            address,
            city,
            postal_code,
            country,
            home_phone,
            extension,
            notes,
            recipient_id,
            recipient_last_name,
            recipient_first_name,
        }
    }
}

impl From<ProductWithSupplierRow> for ProductWithSupplierResponse {
    fn from(
        (
            id,
            name,
            qt_per_unit,
            unit_price,
            units_in_stock,
            units_on_order,
            reorder_level,
            discontinued,
            supplier_id,
            s_id,
            s_company_name,
            s_contact_name,
            s_contact_title,
            s_address,
            s_city,
            s_region,
            s_postal_code,
            s_country,
            s_phone,
        ): ProductWithSupplierRow,
    ) -> Self {
        Self {
            id,
            name,
            qt_per_unit,
            unit_price,
            units_in_stock,
            units_on_order,
            reorder_level,
            discontinued,
            supplier_id,
            supplier: SupplierResponse {
                id: s_id,
                company_name: s_company_name,
                contact_name: s_contact_name,
                contact_title: s_contact_title,
                address: s_address,
                city: s_city,
                region: s_region,
                postal_code: s_postal_code,
                country: s_country,
                phone: s_phone,
            },
        }
    }
}

impl From<OrderAggregateRow> for OrderWithDetailsResponse {
    fn from(
        (
            id,
            shipped_date,
            ship_name,
            ship_city,
            ship_country,
            products_count,
            quantity_sum,
            total_price,
        ): OrderAggregateRow,
    ) -> Self {
        Self {
            id,
            shipped_date,
            ship_name,
            ship_city,
            ship_country,
            products_count,
            quantity_sum: quantity_sum as f64,
            total_price,
        }
    }
}

impl From<DetailWithProductRow> for OrderDetailProductResponse {
    fn from(
        (unit_price, quantity, discount, order_id, product_id, product_name): DetailWithProductRow,
    ) -> Self {
        Self {
            unit_price,
            quantity,
            discount,
            order_id,
            product_id,
            product_name: product_name.unwrap_or_default(),
        }
    }
}
