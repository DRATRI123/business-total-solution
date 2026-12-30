use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum SyncEntity {
        CatalogItem = "catalog_item", Customer = "customer", PriceList = "price_list",
        PriceListItem = "price_list_item", Warehouse = "warehouse",
    }
    /// Payload types: OrderInput, PosSaleInput (with `offline`), PaymentInput, VisitInput, NewCustomer.
    /// Payload `id` must be set and is the id of the created record.
    pub enum MutationKind {
        OrderCreate = "order.create", PosSaleCreate = "pos_sale.create", PaymentCreate = "payment.create",
        VisitCreate = "visit.create", CustomerCreate = "customer.create",
    }
    pub enum MutationStatus { Applied = "applied", Rejected = "rejected" }
}

dto! {
    pub struct DeviceInput {
        pub name: String,
        pub warehouse_id: Option<Uuid>,
    }
    pub struct DeviceUpdate { pub name: String, pub warehouse_id: Option<Uuid>, pub is_active: bool }
    pub struct Device {
        pub id: Uuid,
        /// Invoice series of this till, e.g. "P01".
        pub code: String,
        pub name: String,
        pub warehouse_id: Option<Uuid>,
        pub is_active: bool,
        /// Current fiscal year ("26-27") in the organization's timezone.
        pub fiscal_year: String,
        /// Highest serial the server has seen for this device in `fiscal_year`.
        pub last_invoice_serial: i64,
    }
    pub struct VisitInput {
        pub id: Option<Uuid>,
        pub customer_id: Uuid,
        pub visited_at: DateTime<Utc>,
        pub latitude: Option<Decimal>,
        pub longitude: Option<Decimal>,
        pub purpose: String,
        pub outcome: Option<String>,
        pub notes: Option<String>,
        pub next_visit_date: Option<NaiveDate>,
        pub order_id: Option<Uuid>,
    }
    pub struct Visit {
        pub id: Uuid,
        pub user_id: Uuid,
        pub user_name: String,
        pub customer_id: Uuid,
        pub customer_name: String,
        pub visited_at: DateTime<Utc>,
        pub latitude: Option<Decimal>,
        pub longitude: Option<Decimal>,
        pub purpose: String,
        pub outcome: Option<String>,
        pub notes: Option<String>,
        pub next_visit_date: Option<NaiveDate>,
        pub order_id: Option<Uuid>,
    }
    pub struct NewCustomer {
        pub id: Uuid,
        #[serde(flatten)]
        pub customer: crate::parties::CustomerInput,
    }
    pub struct Mutation {
        /// Idempotency key: pushing the same id again returns the stored result.
        pub id: Uuid,
        pub kind: MutationKind,
        #[schema(value_type = Object)]
        pub payload: serde_json::Value,
        pub created_at: DateTime<Utc>,
    }
    /// At most 100 mutations; applied in order, each in its own transaction. A transient server
    /// failure stops the batch: results then cover only the mutations that were decided.
    pub struct PushRequest { pub device_id: Option<Uuid>, pub mutations: Vec<Mutation> }
    pub struct MutationResult {
        pub id: Uuid,
        pub status: MutationStatus,
        /// Id of the created record when applied.
        pub record_id: Option<Uuid>,
        /// order_no / invoice_no / payment_no assigned by the server.
        pub document_no: Option<String>,
        /// Total the server computed, for orders and POS bills.
        #[serde(default)]
        pub grand_total: Option<Decimal>,
        pub error_code: Option<String>,
        pub error_message: Option<String>,
        pub warnings: Vec<String>,
    }
    pub struct PushResponse { pub results: Vec<MutationResult> }
    pub struct Change {
        pub entity: SyncEntity,
        pub id: Uuid,
        pub deleted: bool,
        /// Full record (CatalogItem, Customer, PriceList, PriceListItem or Warehouse); null when deleted.
        #[schema(value_type = Option<Object>)]
        pub data: Option<serde_json::Value>,
    }
    pub struct PullResponse {
        /// Opaque; send back as `cursor`. Omit on the first pull to get everything.
        pub cursor: String,
        pub has_more: bool,
        pub changes: Vec<Change>,
    }
    pub struct StockLevel {
        pub warehouse_id: Uuid,
        pub variant_id: Uuid,
        pub available: Decimal,
    }
    pub struct RejectedMutation {
        pub mutation_id: Uuid,
        pub user_name: String,
        pub kind: MutationKind,
        #[schema(value_type = Object)]
        pub payload: serde_json::Value,
        pub error_code: Option<String>,
        pub error_message: Option<String>,
        pub processed_at: DateTime<Utc>,
    }
    pub struct ResolveRejectedRequest { pub note: String }
}
