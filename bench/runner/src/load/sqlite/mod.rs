//! SQLite-family targets: the schema, response shapes, dataset and hand-written
//! SQL every driver shares, with one module per driver.

use super::pool::{AsyncResourcePool, PooledResource};
use super::*;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router, debug_handler};
use drizzle::core::expr::{alias, coalesce, count, eq, like, sum};
use drizzle::sqlite::prelude::*;
use drizzle_seed::SeedConfig;

// libsql has a history of crashing the benchmark process on Windows and macOS,
// so it is off by default and its CI family is Linux-only; a default build
// never links it.
#[cfg(feature = "libsql")]
pub(super) mod libsql_driver;
pub(super) mod rusqlite_driver;
pub(super) mod turso_driver;

#[SQLiteTable(name = "customers")]
struct Customer {
    #[column(primary)]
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

#[SQLiteTable(name = "employees")]
struct Employee {
    #[column(primary)]
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: i64,
    hire_date: i64,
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

#[SQLiteTable(name = "orders")]
struct Order {
    #[column(primary)]
    id: i32,
    order_date: i64,
    required_date: i64,
    shipped_date: Option<i64>,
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

#[SQLiteTable(name = "suppliers")]
struct Supplier {
    #[column(primary)]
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

#[SQLiteTable(name = "products")]
struct Product {
    #[column(primary)]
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

#[SQLiteTable(name = "order_details")]
struct Detail {
    unit_price: f64,
    quantity: i32,
    discount: f64,
    #[column(references = Order::id)]
    order_id: i32,
    #[column(references = Product::id)]
    product_id: i32,
}

#[derive(SQLiteSchema)]
struct Schema {
    customer: Customer,
    employee: Employee,
    order: Order,
    supplier: Supplier,
    product: Product,
    detail: Detail,
}

const CREATE_INDEXES_SQL: &str = "
    CREATE INDEX IF NOT EXISTS idx_employees_recipient ON employees(recipient_id);
    CREATE INDEX IF NOT EXISTS idx_products_supplier ON products(supplier_id);
    CREATE INDEX IF NOT EXISTS idx_details_order ON order_details(order_id);
    CREATE INDEX IF NOT EXISTS idx_details_product ON order_details(product_id);";

/// Page cache and memory map of every pooled connection, and the TypeScript
/// SQLite targets' `READ_PRAGMAS` in `bench/targets/sqlite-common.ts`. A change
/// here without the matching change there makes the families incomparable.
///
/// SQLite ships a 2 MiB page cache and no memory map at all. The benchmark
/// dataset is ~50k orders and ~300k detail rows, which fits in RAM several times
/// over, so those defaults mean re-reading pages the machine is already holding.
/// Neither is a correctness trade: the pools only read. turso has no `mmap_size`
/// pragma, so it takes the page cache alone; its specs say so.
const READ_CACHE_KIB: i64 = 65_536;
const READ_MMAP_BYTES: i64 = 268_435_456;

/// The dataset, identical for every SQLite-family target. The batch size keeps
/// a statement small enough for turso, the strictest of the three drivers.
fn seed_statements(schema: &Schema, seed: u64) -> Vec<drizzle_seed::SQLiteSeedStatement> {
    SeedConfig::sqlite(schema)
        .seed(seed)
        .max_params(500)
        .count(&schema.customer, super::SEED_CUSTOMERS)
        .count(&schema.employee, super::SEED_EMPLOYEES)
        .count(&schema.supplier, super::SEED_SUPPLIERS)
        .count(&schema.product, super::SEED_PRODUCTS)
        .count(&schema.order, super::SEED_ORDERS)
        .relation(&schema.order, &schema.detail, 6)
        .generate()
        .collect()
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmployeeResponse {
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: i64,
    hire_date: i64,
    address: String,
    city: String,
    postal_code: String,
    country: String,
    home_phone: String,
    extension: i32,
    notes: String,
    recipient_id: Option<i32>,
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmployeeWithRecipientResponse {
    id: i32,
    last_name: String,
    first_name: Option<String>,
    title: String,
    title_of_courtesy: String,
    birth_date: i64,
    hire_date: i64,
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
    shipped_date: Option<i64>,
    ship_name: String,
    ship_city: String,
    ship_country: String,
    products_count: i32,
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

/// `/order-with-details*`: one order and its detail rows.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SingleOrderResponse<D> {
    id: i32,
    order_date: i64,
    required_date: i64,
    shipped_date: Option<i64>,
    ship_via: i32,
    freight: f64,
    ship_name: String,
    ship_city: String,
    ship_region: Option<String>,
    ship_postal_code: Option<String>,
    ship_country: String,
    customer_id: i32,
    employee_id: i32,
    details: Vec<D>,
}

type SingleOrderWithDetailsResponse = SingleOrderResponse<OrderDetailResponse>;
type SingleOrderWithDetailsAndProductsResponse = SingleOrderResponse<OrderDetailProductResponse>;

impl<D> SingleOrderResponse<D> {
    fn new(order: SelectOrder, details: Vec<D>) -> Self {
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

/// Attach the detail rows to the (zero or one) orders a route looked up.
fn with_details<D: Clone>(
    orders: Vec<SelectOrder>,
    details: Vec<D>,
) -> Vec<SingleOrderResponse<D>> {
    orders
        .into_iter()
        .map(|order| SingleOrderResponse::new(order, details.clone()))
        .collect()
}

/// Convert decoded rows into the response shape.
fn into_response<R, T: From<R>>(rows: Vec<R>) -> Vec<T> {
    rows.into_iter().map(T::from).collect()
}

// ---------------------------------------------------------------------------
// Joined rows of the select builder
// ---------------------------------------------------------------------------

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

type EmployeeWithRecipientRow = (
    i32,
    String,
    Option<String>,
    String,
    String,
    i64,
    i64,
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

// SQLite's `sum()` over an integer column yields an integer; the JSON contract
// reports it as a number either way.
type OrderAggregateRow = (i32, Option<i64>, String, String, String, i32, i64, f64);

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

// ---------------------------------------------------------------------------
// Hand-written SQL and row decoding of the raw baselines
// ---------------------------------------------------------------------------

const SQL_CUSTOMERS: &str = "SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax FROM customers ORDER BY id LIMIT ?1 OFFSET ?2";
const SQL_CUSTOMER_BY_ID: &str = "SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax FROM customers WHERE id = ?1";
const SQL_EMPLOYEES: &str = "SELECT id, last_name, first_name, title, title_of_courtesy, birth_date, hire_date, address, city, postal_code, country, home_phone, extension, notes, recipient_id FROM employees ORDER BY id LIMIT ?1 OFFSET ?2";
const SQL_SUPPLIERS: &str = "SELECT id, company_name, contact_name, contact_title, address, city, region, postal_code, country, phone FROM suppliers ORDER BY id LIMIT ?1 OFFSET ?2";
const SQL_SUPPLIER_BY_ID: &str = "SELECT id, company_name, contact_name, contact_title, address, city, region, postal_code, country, phone FROM suppliers WHERE id = ?1";
const SQL_PRODUCTS: &str = "SELECT id, name, qt_per_unit, unit_price, units_in_stock, units_on_order, reorder_level, discontinued, supplier_id FROM products ORDER BY id LIMIT ?1 OFFSET ?2";
const SQL_EMPLOYEE_WITH_RECIPIENT: &str = "SELECT e.id, e.last_name, e.first_name, e.title, e.title_of_courtesy, e.birth_date, e.hire_date, e.address, e.city, e.postal_code, e.country, e.home_phone, e.extension, e.notes, e.recipient_id, r.last_name, r.first_name FROM employees e LEFT JOIN employees r ON e.recipient_id = r.id WHERE e.id = ?1";
const SQL_PRODUCT_WITH_SUPPLIER: &str = "SELECT p.id, p.name, p.qt_per_unit, p.unit_price, p.units_in_stock, p.units_on_order, p.reorder_level, p.discontinued, p.supplier_id, s.id, s.company_name, s.contact_name, s.contact_title, s.address, s.city, s.region, s.postal_code, s.country, s.phone FROM products p INNER JOIN suppliers s ON p.supplier_id = s.id WHERE p.id = ?1";
// `0.0` rather than `0`: an empty group would otherwise make COALESCE return an
// INTEGER, which libsql does not decode as `f64`.
const SQL_ORDERS_WITH_DETAILS: &str = "SELECT o.id, o.shipped_date, o.ship_name, o.ship_city, o.ship_country, count(d.product_id) AS products_count, COALESCE(sum(d.quantity), 0) AS quantity_sum, COALESCE(sum(d.quantity * d.unit_price), 0.0) AS total_price FROM orders o LEFT JOIN order_details d ON o.id = d.order_id GROUP BY o.id ORDER BY o.id ASC LIMIT ?1 OFFSET ?2";
const SQL_ORDER_BY_ID: &str = "SELECT id, order_date, required_date, shipped_date, ship_via, freight, ship_name, ship_city, ship_region, ship_postal_code, ship_country, customer_id, employee_id FROM orders WHERE id = ?1";
const SQL_ORDER_DETAILS: &str = "SELECT unit_price, quantity, discount, order_id, product_id FROM order_details WHERE order_id = ?1";
const SQL_ORDER_DETAIL_PRODUCTS: &str = "SELECT d.unit_price, d.quantity, d.discount, d.order_id, d.product_id, p.name FROM order_details d LEFT JOIN products p ON d.product_id = p.id WHERE d.order_id = ?1";
const SQL_SEARCH_CUSTOMER: &str = "SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax FROM customers WHERE company_name LIKE ?1";
const SQL_SEARCH_PRODUCT: &str = "SELECT id, name, qt_per_unit, unit_price, units_in_stock, units_on_order, reorder_level, discontinued, supplier_id FROM products WHERE name LIKE ?1";

/// Define the raw baselines' row decoders for one driver. The drivers' `Row`
/// types share a `get(index) -> Result<T>` but no trait. A failed decode is an
/// error the runner counts, never a default value.
macro_rules! row_decoders {
    ($row:ty, $result:ident) => {
        fn customer_from_row(row: &$row) -> $result<CustomerResponse> {
            Ok(CustomerResponse {
                id: row.get(0)?,
                company_name: row.get(1)?,
                contact_name: row.get(2)?,
                contact_title: row.get(3)?,
                address: row.get(4)?,
                city: row.get(5)?,
                postal_code: row.get(6)?,
                region: row.get(7)?,
                country: row.get(8)?,
                phone: row.get(9)?,
                fax: row.get(10)?,
            })
        }

        fn employee_from_row(row: &$row) -> $result<EmployeeResponse> {
            Ok(EmployeeResponse {
                id: row.get(0)?,
                last_name: row.get(1)?,
                first_name: row.get(2)?,
                title: row.get(3)?,
                title_of_courtesy: row.get(4)?,
                birth_date: row.get(5)?,
                hire_date: row.get(6)?,
                address: row.get(7)?,
                city: row.get(8)?,
                postal_code: row.get(9)?,
                country: row.get(10)?,
                home_phone: row.get(11)?,
                extension: row.get(12)?,
                notes: row.get(13)?,
                recipient_id: row.get(14)?,
            })
        }

        fn supplier_from_row(row: &$row) -> $result<SupplierResponse> {
            Ok(SupplierResponse {
                id: row.get(0)?,
                company_name: row.get(1)?,
                contact_name: row.get(2)?,
                contact_title: row.get(3)?,
                address: row.get(4)?,
                city: row.get(5)?,
                region: row.get(6)?,
                postal_code: row.get(7)?,
                country: row.get(8)?,
                phone: row.get(9)?,
            })
        }

        fn product_from_row(row: &$row) -> $result<ProductResponse> {
            Ok(ProductResponse {
                id: row.get(0)?,
                name: row.get(1)?,
                qt_per_unit: row.get(2)?,
                unit_price: row.get(3)?,
                units_in_stock: row.get(4)?,
                units_on_order: row.get(5)?,
                reorder_level: row.get(6)?,
                discontinued: row.get(7)?,
                supplier_id: row.get(8)?,
            })
        }

        fn employee_with_recipient_from_row(row: &$row) -> $result<EmployeeWithRecipientResponse> {
            Ok(EmployeeWithRecipientResponse {
                id: row.get(0)?,
                last_name: row.get(1)?,
                first_name: row.get(2)?,
                title: row.get(3)?,
                title_of_courtesy: row.get(4)?,
                birth_date: row.get(5)?,
                hire_date: row.get(6)?,
                address: row.get(7)?,
                city: row.get(8)?,
                postal_code: row.get(9)?,
                country: row.get(10)?,
                home_phone: row.get(11)?,
                extension: row.get(12)?,
                notes: row.get(13)?,
                recipient_id: row.get(14)?,
                recipient_last_name: row.get(15)?,
                recipient_first_name: row.get(16)?,
            })
        }

        fn product_with_supplier_from_row(row: &$row) -> $result<ProductWithSupplierResponse> {
            Ok(ProductWithSupplierResponse {
                id: row.get(0)?,
                name: row.get(1)?,
                qt_per_unit: row.get(2)?,
                unit_price: row.get(3)?,
                units_in_stock: row.get(4)?,
                units_on_order: row.get(5)?,
                reorder_level: row.get(6)?,
                discontinued: row.get(7)?,
                supplier_id: row.get(8)?,
                supplier: SupplierResponse {
                    id: row.get(9)?,
                    company_name: row.get(10)?,
                    contact_name: row.get(11)?,
                    contact_title: row.get(12)?,
                    address: row.get(13)?,
                    city: row.get(14)?,
                    region: row.get(15)?,
                    postal_code: row.get(16)?,
                    country: row.get(17)?,
                    phone: row.get(18)?,
                },
            })
        }

        fn order_from_row(row: &$row) -> $result<SelectOrder> {
            Ok(SelectOrder {
                id: row.get(0)?,
                order_date: row.get(1)?,
                required_date: row.get(2)?,
                shipped_date: row.get(3)?,
                ship_via: row.get(4)?,
                freight: row.get(5)?,
                ship_name: row.get(6)?,
                ship_city: row.get(7)?,
                ship_region: row.get(8)?,
                ship_postal_code: row.get(9)?,
                ship_country: row.get(10)?,
                customer_id: row.get(11)?,
                employee_id: row.get(12)?,
            })
        }

        fn detail_from_row(row: &$row) -> $result<OrderDetailResponse> {
            Ok(OrderDetailResponse {
                unit_price: row.get(0)?,
                quantity: row.get(1)?,
                discount: row.get(2)?,
                order_id: row.get(3)?,
                product_id: row.get(4)?,
            })
        }

        fn detail_product_from_row(row: &$row) -> $result<OrderDetailProductResponse> {
            let product_name: Option<String> = row.get(5)?;
            Ok(OrderDetailProductResponse {
                unit_price: row.get(0)?,
                quantity: row.get(1)?,
                discount: row.get(2)?,
                order_id: row.get(3)?,
                product_id: row.get(4)?,
                product_name: product_name.unwrap_or_default(),
            })
        }
    };
}
use row_decoders;

/// The aggregate row of [`SQL_ORDERS_WITH_DETAILS`]. turso does not run it.
macro_rules! order_aggregate_decoder {
    ($row:ty, $result:ident) => {
        fn order_aggregate_from_row(row: &$row) -> $result<OrderWithDetailsResponse> {
            let quantity_sum: i64 = row.get(6)?;
            Ok(OrderWithDetailsResponse {
                id: row.get(0)?,
                shipped_date: row.get(1)?,
                ship_name: row.get(2)?,
                ship_city: row.get(3)?,
                ship_country: row.get(4)?,
                products_count: row.get(5)?,
                quantity_sum: quantity_sum as f64,
                total_price: row.get(7)?,
            })
        }
    };
}
use order_aggregate_decoder;
