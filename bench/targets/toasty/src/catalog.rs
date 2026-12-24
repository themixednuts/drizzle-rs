// The query catalog, written once for both backends. `pg.rs` and `turso.rs`
// `include!` this file after defining `Date` (the type of a date column) and
// `contains` (the case-insensitive match): toasty's models are bound to column
// types, so the same source has to be compiled once per backend.

use crate::common::{DynError, QueryParams};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::collections::BTreeMap;
use toasty::{Connection, Db};

const SEED_CUSTOMERS: i32 = 10_000;
const SEED_EMPLOYEES: i32 = 200;
const SEED_ORDERS: i32 = 50_000;
const SEED_SUPPLIERS: i32 = 1_000;
const SEED_PRODUCTS: i32 = 5_000;

type HttpResult<T> = Result<Json<T>, StatusCode>;

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Debug, toasty::Model)]
#[table = "customers"]
pub struct Customer {
    #[key]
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

#[derive(Debug, toasty::Model)]
#[table = "employees"]
pub struct Employee {
    #[key]
    pub id: i32,
    pub last_name: String,
    pub first_name: Option<String>,
    pub title: String,
    pub title_of_courtesy: String,
    pub birth_date: Date,
    pub hire_date: Date,
    pub address: String,
    pub city: String,
    pub postal_code: String,
    pub country: String,
    pub home_phone: String,
    pub extension: i32,
    pub notes: String,
    pub recipient_id: Option<i32>,
    #[belongs_to(key = recipient_id, references = id)]
    pub recipient: toasty::Deferred<Option<Self>>,
}

#[derive(Debug, toasty::Model)]
#[table = "suppliers"]
pub struct Supplier {
    #[key]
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

#[derive(Debug, toasty::Model)]
#[table = "products"]
pub struct Product {
    #[key]
    pub id: i32,
    pub name: String,
    pub qt_per_unit: String,
    pub unit_price: f64,
    pub units_in_stock: i32,
    pub units_on_order: i32,
    pub reorder_level: i32,
    pub discontinued: i32,
    pub supplier_id: i32,
    #[belongs_to(key = supplier_id, references = id)]
    pub supplier: toasty::Deferred<Supplier>,
}

#[derive(Debug, toasty::Model)]
#[table = "orders"]
pub struct Order {
    #[key]
    pub id: i32,
    pub order_date: Date,
    pub required_date: Date,
    pub shipped_date: Option<Date>,
    pub ship_via: i32,
    pub freight: f64,
    pub ship_name: String,
    pub ship_city: String,
    pub ship_region: Option<String>,
    pub ship_postal_code: Option<String>,
    pub ship_country: String,
    pub customer_id: i32,
    pub employee_id: i32,
    #[has_many]
    pub details: toasty::Deferred<Vec<OrderDetail>>,
}

#[derive(Debug, toasty::Model)]
#[table = "order_details"]
#[key(order_id, product_id)]
pub struct OrderDetail {
    pub unit_price: f64,
    pub quantity: i32,
    pub discount: f64,
    pub order_id: i32,
    pub product_id: i32,
    #[belongs_to(key = order_id, references = id)]
    pub order: toasty::Deferred<Order>,
    #[belongs_to(key = product_id, references = id)]
    pub product: toasty::Deferred<Product>,
}

// ---------------------------------------------------------------------------
// Responses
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

impl From<Customer> for CustomerResponse {
    fn from(row: Customer) -> Self {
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
    birth_date: Date,
    hire_date: Date,
    address: String,
    city: String,
    postal_code: String,
    country: String,
    home_phone: String,
    extension: i32,
    notes: String,
    recipient_id: Option<i32>,
}

impl From<Employee> for EmployeeResponse {
    fn from(row: Employee) -> Self {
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
    birth_date: Date,
    hire_date: Date,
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

impl From<Supplier> for SupplierResponse {
    fn from(row: Supplier) -> Self {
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

impl From<Product> for ProductResponse {
    fn from(row: Product) -> Self {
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
    shipped_date: Option<Date>,
    ship_name: String,
    ship_city: String,
    ship_country: String,
    products_count: i32,
    quantity_sum: f64,
    total_price: f64,
}

#[derive(Debug, Serialize)]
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
struct OrderDetailProductResponse {
    unit_price: f64,
    quantity: i32,
    discount: f64,
    order_id: i32,
    product_id: i32,
    product_name: String,
}

impl From<Employee> for EmployeeWithRecipientResponse {
    fn from(row: Employee) -> Self {
        let recipient = row.recipient.into_inner();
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
            recipient_last_name: recipient.as_ref().map(|r| r.last_name.clone()),
            recipient_first_name: recipient.and_then(|r| r.first_name),
        }
    }
}

impl From<Product> for ProductWithSupplierResponse {
    fn from(row: Product) -> Self {
        let supplier = row.supplier.into_inner().into();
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
            supplier,
        }
    }
}

impl From<OrderDetail> for OrderDetailResponse {
    fn from(row: OrderDetail) -> Self {
        Self {
            unit_price: row.unit_price,
            quantity: row.quantity,
            discount: row.discount,
            order_id: row.order_id,
            product_id: row.product_id,
        }
    }
}

impl From<OrderDetail> for OrderDetailProductResponse {
    fn from(row: OrderDetail) -> Self {
        Self {
            unit_price: row.unit_price,
            quantity: row.quantity,
            discount: row.discount,
            order_id: row.order_id,
            product_id: row.product_id,
            product_name: row.product.into_inner().name,
        }
    }
}

/// `/order-with-details*`: one order and its detail rows.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SingleOrderResponse<D> {
    id: i32,
    order_date: Date,
    required_date: Date,
    shipped_date: Option<Date>,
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

impl<D: From<OrderDetail>> From<Order> for SingleOrderResponse<D> {
    fn from(order: Order) -> Self {
        let details = order.details.into_inner().into_iter().map(D::from).collect();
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

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

fn models() -> toasty::ModelSet {
    toasty::models!(Customer, Employee, Supplier, Product, Order, OrderDetail)
}

fn router(db: Db) -> Router {
    Router::new()
        .route("/stats", get(crate::stats))
        .route("/customers", get(customers))
        .route("/customer-by-id", get(customer_by_id))
        .route("/employees", get(employees))
        .route("/suppliers", get(suppliers))
        .route("/supplier-by-id", get(supplier_by_id))
        .route("/products", get(products))
        .route("/employee-with-recipient", get(employee_with_recipient))
        .route("/product-with-supplier", get(product_with_supplier))
        .route("/orders-with-details", get(orders_with_details))
        .route("/order-with-details", get(order_with_details))
        .route(
            "/order-with-details-and-products",
            get(order_with_details_and_products),
        )
        .route("/search-customer", get(search_customer))
        .route("/search-product", get(search_product))
        .with_state(db)
}

/// Open every pooled connection and hold them all at once, so none is opened
/// inside the measured window.
async fn open_pool(db: &Db, size: usize) -> Result<Vec<Connection>, DynError> {
    let mut connections = Vec::with_capacity(size);
    for _ in 0..size {
        connections.push(db.connection().await?);
    }
    Ok(connections)
}

/// One connection per request, like every other target.
async fn acquire(db: &Db) -> Result<Connection, StatusCode> {
    db.connection().await.map_err(internal)
}

fn internal(_err: toasty::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

fn respond<R, T: From<R>>(rows: toasty::Result<Vec<R>>) -> HttpResult<Vec<T>> {
    let rows = rows.map_err(internal)?;
    Ok(Json(rows.into_iter().map(T::from).collect()))
}

async fn customers(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<CustomerResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Customer::all()
            .order_by(Customer::fields().id().asc())
            .limit(params.limit_or(50))
            .offset(params.offset())
            .exec(&mut conn)
            .await,
    )
}

async fn customer_by_id(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<CustomerResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Customer::filter(Customer::fields().id().eq(params.id_mod(SEED_CUSTOMERS)))
            .exec(&mut conn)
            .await,
    )
}

async fn employees(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<EmployeeResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Employee::all()
            .order_by(Employee::fields().id().asc())
            .limit(params.limit_or(50))
            .offset(params.offset())
            .exec(&mut conn)
            .await,
    )
}

async fn suppliers(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<SupplierResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Supplier::all()
            .order_by(Supplier::fields().id().asc())
            .limit(params.limit_or(50))
            .offset(params.offset())
            .exec(&mut conn)
            .await,
    )
}

async fn supplier_by_id(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<SupplierResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Supplier::filter(Supplier::fields().id().eq(params.id_mod(SEED_SUPPLIERS)))
            .exec(&mut conn)
            .await,
    )
}

async fn products(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<ProductResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Product::all()
            .order_by(Product::fields().id().asc())
            .limit(params.limit_or(50))
            .offset(params.offset())
            .exec(&mut conn)
            .await,
    )
}

async fn employee_with_recipient(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<EmployeeWithRecipientResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Employee::filter(Employee::fields().id().eq(params.id_mod(SEED_EMPLOYEES)))
            .include(Employee::fields().recipient())
            .exec(&mut conn)
            .await,
    )
}

async fn product_with_supplier(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<ProductWithSupplierResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Product::filter(Product::fields().id().eq(params.id_mod(SEED_PRODUCTS)))
            .include(Product::fields().supplier())
            .exec(&mut conn)
            .await,
    )
}

/// Toasty has no `GROUP BY` or `SUM`, so this is the order page plus the detail
/// rows of its id range, summed here: the shape the built-in turso targets use.
async fn orders_with_details(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<OrderWithDetailsResponse>> {
    let mut conn = acquire(&db).await?;
    let orders = Order::all()
        .order_by(Order::fields().id().asc())
        .limit(params.limit_or(50))
        .offset(params.offset())
        .exec(&mut conn)
        .await
        .map_err(internal)?;
    let (Some(first), Some(last)) = (orders.first(), orders.last()) else {
        return Ok(Json(Vec::new()));
    };
    let details = OrderDetail::filter(OrderDetail::fields().order_id().between(first.id, last.id))
        .exec(&mut conn)
        .await
        .map_err(internal)?;

    let mut aggregates: BTreeMap<i32, (i32, f64, f64)> = BTreeMap::new();
    for detail in details {
        let entry = aggregates.entry(detail.order_id).or_default();
        entry.0 += 1;
        entry.1 += f64::from(detail.quantity);
        entry.2 += f64::from(detail.quantity) * detail.unit_price;
    }
    Ok(Json(
        orders
            .into_iter()
            .map(|order| {
                let (products_count, quantity_sum, total_price) =
                    aggregates.get(&order.id).copied().unwrap_or_default();
                OrderWithDetailsResponse {
                    id: order.id,
                    shipped_date: order.shipped_date,
                    ship_name: order.ship_name,
                    ship_city: order.ship_city,
                    ship_country: order.ship_country,
                    products_count,
                    quantity_sum,
                    total_price,
                }
            })
            .collect(),
    ))
}

async fn order_with_details(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<SingleOrderResponse<OrderDetailResponse>>> {
    let mut conn = acquire(&db).await?;
    respond(
        Order::filter(Order::fields().id().eq(params.id_mod(SEED_ORDERS)))
            .include(Order::fields().details())
            .exec(&mut conn)
            .await,
    )
}

async fn order_with_details_and_products(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<SingleOrderResponse<OrderDetailProductResponse>>> {
    let mut conn = acquire(&db).await?;
    respond(
        Order::filter(Order::fields().id().eq(params.id_mod(SEED_ORDERS)))
            .include(Order::fields().details().product())
            .exec(&mut conn)
            .await,
    )
}

async fn search_customer(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<CustomerResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Customer::filter(contains(
            Customer::fields().company_name(),
            params.pattern(),
        ))
        .exec(&mut conn)
        .await,
    )
}

async fn search_product(
    State(db): State<Db>,
    Query(params): Query<QueryParams>,
) -> HttpResult<Vec<ProductResponse>> {
    let mut conn = acquire(&db).await?;
    respond(
        Product::filter(contains(Product::fields().name(), params.pattern()))
            .exec(&mut conn)
            .await,
    )
}
