pub mod accounting;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod extract;
pub mod inventory;
pub mod invoicing;
pub mod kernel;
pub mod organizations;
pub mod parties;
pub mod payments;
pub mod pricing;
pub mod products;
pub mod purchases;
pub mod reports;
pub mod sales;
pub mod sync;
pub mod visits;
pub mod warehouses;

/// What a module file needs for a typical handler.
pub mod prelude {
    pub use crate::{
        AppState,
        auth::Session,
        db::Tx,
        error::{ApiError, ApiResult},
        extract::{Json, Path, Query},
        kernel::{audit, idempotency, ledger, numbering, stock, validate::Validator},
    };
    pub use businessos_contracts::common::{Created, ErrorBody, ListQuery, Page};
    pub use rust_decimal::Decimal;
    pub use utoipa_axum::{router::OpenApiRouter, routes};
    pub use uuid::Uuid;
}

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    extract::State,
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
};
use businessos_contracts as c;
use tower_http::{
    cors::CorsLayer, limit::RequestBodyLimitLayer, set_header::SetResponseHeaderLayer, timeout::TimeoutLayer,
    trace::TraceLayer,
};
use utoipa::OpenApi;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Clone)]
pub struct AppState {
    pub db: db::Db,
    pub config: Arc<config::Config>,
    pub login_limiter: Arc<auth::RateLimiter>,
}

impl AppState {
    pub fn new(db: db::Db, config: config::Config) -> Self {
        Self { db, config: Arc::new(config), login_limiter: Default::default() }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "BusinessOS API", version = "1", description = "See docs/contracts/README.md"),
    modifiers(&BearerAuth),
    security(("bearer" = [])),
    // Registered up front so clients can generate types for the whole contract.
    components(schemas(
        c::Channel, c::PriceSource,
        c::auth::RegisterOrganizationRequest,
        c::auth::LoginRequest,
        c::auth::RefreshRequest,
        c::auth::SessionResponse,
        c::auth::Me,
        c::auth::Organization,
        c::auth::OrganizationInput,
        c::auth::User,
        c::auth::CreateUserRequest,
        c::auth::UpdateUserRequest,
        c::auth::Role,
        c::auth::RoleInput,
        c::auth::AuditEntry,
        c::auth::Territory,
        c::auth::TerritoryInput,
        c::catalog::Category,
        c::catalog::CategoryInput,
        c::catalog::Product,
        c::catalog::Variant,
        c::catalog::ProductInput,
        c::catalog::VariantInput,
        c::catalog::CatalogItem,
        c::catalog::PriceList,
        c::catalog::PriceListInput,
        c::catalog::PriceListItem,
        c::catalog::PriceListItemInput,
        c::catalog::PriceListItemsInput,
        c::common::ErrorBody,
        c::common::ErrorDetail,
        c::common::Created,
        c::finance::PaymentMethod,
        c::finance::PaymentDirection,
        c::finance::AllocationInput,
        c::finance::CustomerAdvance,
        c::finance::ApplyAdvanceRequest,
        c::finance::ApplyAdvanceResult,
        c::sync::DeviceUpdate,
        c::finance::PaymentInput,
        c::finance::Payment,
        c::finance::TrialBalanceRow,
        c::finance::TrialBalance,
        c::inventory::MovementKind,
        c::inventory::Warehouse,
        c::inventory::WarehouseInput,
        c::inventory::StockRow,
        c::inventory::StockMovement,
        c::inventory::BatchInput,
        c::inventory::AdjustmentLine,
        c::inventory::AdjustmentRequest,
        c::inventory::TransferLine,
        c::inventory::TransferRequest,
        c::parties::CustomerType,
        c::parties::PartyStatus,
        c::parties::Customer,
        c::parties::CustomerInput,
        c::parties::Supplier,
        c::parties::SupplierInput,
        c::parties::LedgerLine,
        c::parties::PartyLedger,
        c::purchasing::PurchaseOrderStatus,
        c::purchasing::PurchaseOrder,
        c::purchasing::PurchaseOrderItem,
        c::purchasing::PurchaseOrderInput,
        c::purchasing::PurchaseOrderItemInput,
        c::purchasing::GoodsReceiptInput,
        c::purchasing::GoodsReceiptItemInput,
        c::purchasing::GoodsReceipt,
        c::reports::DashboardSummary,
        c::reports::SalesPoint,
        c::reports::SalesByChannel,
        c::reports::SalesByProduct,
        c::reports::GstSummaryRow,
        c::reports::GstSummary,
        c::reports::ReceivableAgingRow,
        c::sales::OrderStatus,
        c::sales::InvoicePaymentStatus,
        c::sales::OrderItemInput,
        c::sales::OrderInput,
        c::sales::Totals,
        c::sales::QuoteLine,
        c::sales::Quote,
        c::sales::OrderSummary,
        c::sales::OrderItem,
        c::sales::Order,
        c::sales::Shipment,
        c::sales::ApproveOrderRequest,
        c::sales::CancelOrderRequest,
        c::sales::DispatchRequest,
        c::sales::InvoiceSummary,
        c::sales::InvoiceParty,
        c::sales::InvoiceItem,
        c::sales::Invoice,
        c::sales::ReturnItemInput,
        c::sales::ReturnRequest,
        c::sales::CreditNote,
        c::sales::PosTender,
        c::sales::PosSaleInput,
        c::sales::OfflineBill,
        c::sales::PosSaleResult,
        c::sync::SyncEntity,
        c::sync::MutationKind,
        c::sync::MutationStatus,
        c::sync::DeviceInput,
        c::sync::Device,
        c::sync::VisitInput,
        c::sync::Visit,
        c::sync::NewCustomer,
        c::sync::Mutation,
        c::sync::PushRequest,
        c::sync::MutationResult,
        c::sync::PushResponse,
        c::sync::Change,
        c::sync::PullResponse,
        c::sync::StockLevel,
        c::sync::RejectedMutation,
        c::sync::ResolveRejectedRequest
    ))
)]
struct ApiDoc;

struct BearerAuth;
impl utoipa::Modify for BearerAuth {
    fn modify(&self, api: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        api.components.get_or_insert_with(Default::default).add_security_scheme(
            "bearer",
            SecurityScheme::Http(
                HttpBuilder::new().scheme(HttpAuthScheme::Bearer).bearer_format("JWT").build(),
            ),
        );
    }
}

fn api() -> OpenApiRouter<AppState> {
    let v1 = OpenApiRouter::new()
        .merge(auth::router())
        .merge(organizations::router())
        .merge(products::router())
        .merge(pricing::router())
        .merge(parties::router())
        .merge(warehouses::router())
        .merge(inventory::router())
        .merge(purchases::router())
        .merge(sales::router())
        .merge(invoicing::router())
        .merge(payments::router())
        .merge(accounting::router())
        .merge(visits::router())
        .merge(reports::router())
        .merge(sync::router());
    OpenApiRouter::with_openapi(ApiDoc::openapi()).routes(routes!(health)).nest("/api/v1", v1)
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    api().split_for_parts().1
}

/// Reports whether the server can reach its database.
#[utoipa::path(get, path = "/health", security(()), responses((status = 204), (status = 503)))]
async fn health(State(state): State<AppState>) -> StatusCode {
    match sqlx::query("SELECT 1").execute(state.db.pool()).await {
        Ok(_) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub fn app(state: AppState) -> Router {
    let origins: Vec<HeaderValue> =
        state.config.allowed_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("idempotency-key"),
            HeaderName::from_static("x-client-type"),
        ]);
    let fixed = |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    api()
        .split_for_parts()
        .0
        .fallback(|| async { error::ApiError::NotFound("route") })
        .layer(fixed(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(fixed(header::CACHE_CONTROL, "no-store"))
        .layer(fixed(header::CONTENT_SECURITY_POLICY, "default-src 'none'; frame-ancestors 'none'"))
        .layer(cors)
        .layer(RequestBodyLimitLayer::new(2 * 1024 * 1024))
        .layer(TimeoutLayer::with_status_code(StatusCode::GATEWAY_TIMEOUT, Duration::from_secs(30)))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
