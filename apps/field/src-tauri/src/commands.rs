//! What the web view may ask for. Nothing here returns a token or a key.

use std::sync::Arc;

use businessos_offline_core::{
    CatalogHit, DocumentFilter, DocumentStatus, Draft, Error, LocalDocument, SyncStatus,
    contracts::{
        inventory::Warehouse,
        sales::{OrderInput, OrderItemInput},
        sync::{Device, DeviceInput},
    },
};
use chrono::Utc;
use rust_decimal::Decimal;
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::{
    error::{Failure, Result},
    sale::{
        self, CustomerView, FinishedSale, OrderQuote, Receipt, SaleQuote, SaleRequest, Settlement,
        TenderEntry,
    },
    session::{self, App, AppState},
};

type Shared<'a> = State<'a, Arc<App>>;
const MAX_ROWS: u32 = 500;

#[tauri::command]
pub async fn start(app: Shared<'_>) -> Result<AppState> {
    app.start().await
}

#[tauri::command]
pub async fn sign_in(app: Shared<'_>, server: String, email: String, password: String) -> Result<AppState> {
    app.sign_in(&server, &email, &password).await
}

#[tauri::command]
pub async fn sign_out(app: Shared<'_>) -> Result<AppState> {
    app.sign_out().await
}

#[tauri::command(async)]
pub fn sync_status(app: Shared<'_>) -> Result<SyncStatus> {
    Ok(app.session()?.engine.status()?)
}

#[tauri::command(async)]
pub fn waiting_days(app: Shared<'_>) -> Result<Option<i64>> {
    let s = app.session()?;
    session::waiting_days(&s.store, &s.engine.status()?, Utc::now())
}

#[tauri::command(async)]
pub fn sync_now(app: Shared<'_>) -> Result<()> {
    app.session()?.sync();
    Ok(())
}

#[tauri::command(async)]
pub fn scan(app: Shared<'_>, code: String) -> Result<Vec<CatalogHit>> {
    sale::scan(&*app.store()?, &code)
}

#[tauri::command(async)]
pub fn search_catalog(app: Shared<'_>, q: String) -> Result<Vec<CatalogHit>> {
    Ok(app.store()?.search_catalog(&q, None, 30)?)
}

#[tauri::command(async)]
pub fn search_customers(app: Shared<'_>, q: String, limit: u32) -> Result<Vec<CustomerView>> {
    let found = app.store()?.search_customers(&q, limit.min(MAX_ROWS))?;
    Ok(found.into_iter().map(Into::into).collect())
}

#[tauri::command(async)]
pub fn customer(app: Shared<'_>, id: Uuid) -> Result<CustomerView> {
    Ok(app.store()?.customer(id)?.into())
}

#[tauri::command(async)]
pub fn warehouses(app: Shared<'_>) -> Result<Vec<Warehouse>> {
    Ok(app.store()?.warehouses()?)
}

#[tauri::command(async)]
pub fn quote_order(app: Shared<'_>, order: OrderInput) -> Result<OrderQuote> {
    sale::quote_order(&*app.store()?, &order)
}

#[tauri::command(async)]
pub fn quote_sale(
    app: Shared<'_>,
    customer_id: Option<Uuid>,
    items: Vec<OrderItemInput>,
    tenders: Vec<TenderEntry>,
) -> Result<SaleQuote> {
    sale::quote_sale(&*app.store()?, customer_id, &items, &tenders)
}

#[tauri::command(async)]
pub fn complete_sale(app: Shared<'_>, sale: SaleRequest) -> Result<FinishedSale> {
    if sale.tenders.iter().any(|t| too_long(&t.reference, 200)) {
        return Err(Failure::invalid("reference", "is too long"));
    }
    sale::complete_sale(&*app.store()?, sale)
}

#[tauri::command(async)]
pub fn settle_record(
    app: Shared<'_>,
    id: Uuid,
    customer_id: Option<Uuid>,
    tenders: Vec<TenderEntry>,
) -> Result<Settlement> {
    sale::settle_record(&*app.store()?, id, customer_id, &tenders)
}

#[tauri::command(async)]
pub fn receipt(app: Shared<'_>, id: Uuid) -> Result<Receipt> {
    let store = app.store()?;
    sale::receipt(&store, &store.document(id)?, Decimal::ZERO)
}

fn too_long(v: &Option<String>, max: usize) -> bool {
    v.as_ref().is_some_and(|v| v.chars().count() > max)
}

/// The server's length limits: better said now than as a refused record tomorrow.
fn check_lengths(draft: &Draft) -> Result<()> {
    let limits: &[(&str, &Option<String>, usize)] = match draft {
        Draft::Order(o) => &[("notes", &o.notes, 2000)],
        Draft::Payment(p) => &[("reference", &p.reference, 200), ("notes", &p.notes, 2000)],
        Draft::Visit(v) => &[
            ("purpose", &Some(v.purpose.clone()), 200),
            ("outcome", &v.outcome, 500),
            ("notes", &v.notes, 2000),
        ],
        Draft::Customer(n) => &[
            ("name", &Some(n.customer.name.clone()), 200),
            ("contact_person", &n.customer.contact_person, 200),
            ("drug_license_no", &n.customer.drug_license_no, 100),
            ("billing_address", &n.customer.billing_address, 1000),
            ("shipping_address", &n.customer.shipping_address, 1000),
        ],
        Draft::PosSale(_) => &[],
    };
    match limits.iter().find(|(_, v, max)| too_long(v, *max)) {
        Some((field, ..)) => Err(Failure::invalid(field, "is too long")),
        None => Ok(()),
    }
}

/// Orders, payments, visits and new customers. Counter sales go through `complete_sale`.
#[tauri::command(async)]
pub fn save_record(app: Shared<'_>, draft: Draft) -> Result<LocalDocument> {
    check_lengths(&draft)?;
    let store = app.store()?;
    Ok(match draft {
        Draft::Order(d) => store.create_order(d),
        Draft::Payment(d) => store.create_payment(d),
        Draft::Visit(d) => store.create_visit(d),
        Draft::Customer(d) => store.create_customer(d),
        Draft::PosSale(_) => Err(Error::InvalidState("a counter sale is made at the till".into())),
    }?)
}

/// Sends a refused record again, corrected when `draft` is given.
#[tauri::command(async)]
pub fn retry_record(app: Shared<'_>, id: Uuid, draft: Option<Draft>) -> Result<LocalDocument> {
    if let Some(d) = &draft {
        check_lengths(d)?;
    }
    Ok(app.store()?.retry(id, draft)?)
}

#[tauri::command(async)]
pub fn discard_record(app: Shared<'_>, id: Uuid, reason: String) -> Result<LocalDocument> {
    Ok(app.store()?.discard(id, &reason)?)
}

#[tauri::command(async)]
pub fn record(app: Shared<'_>, id: Uuid) -> Result<LocalDocument> {
    Ok(app.store()?.document(id)?)
}

#[tauri::command(async)]
pub fn records(app: Shared<'_>, mut filter: DocumentFilter) -> Result<Vec<LocalDocument>> {
    filter.limit = Some(filter.limit.unwrap_or(50).min(MAX_ROWS));
    Ok(app.store()?.documents(&filter)?)
}

#[derive(Serialize)]
pub struct Refused {
    record: LocalDocument,
    /// Open records that cannot go through before this one is dealt with.
    dependents: Vec<LocalDocument>,
}

#[tauri::command(async)]
pub fn refused_records(app: Shared<'_>) -> Result<Vec<Refused>> {
    let store = app.store()?;
    let with = |status| DocumentFilter { status: Some(status), limit: Some(10_000), ..Default::default() };
    let mut refused = store.documents(&with(DocumentStatus::Rejected))?;
    // Causes before what was refused because of them.
    refused.sort_by_key(|d| (!d.affected_by.is_empty(), d.created_at));
    let mut open = store.documents(&with(DocumentStatus::Pending))?;
    open.retain(|d| !d.affected_by.is_empty());
    open.extend(refused.iter().filter(|d| !d.affected_by.is_empty()).cloned());
    Ok(refused
        .into_iter()
        .map(|record| Refused {
            dependents: open.iter().filter(|d| d.affected_by.contains(&record.id)).cloned().collect(),
            record,
        })
        .collect())
}

#[tauri::command]
pub async fn list_tills(app: Shared<'_>) -> Result<Vec<Device>> {
    let mut tills = app.session()?.http.list_devices().await?;
    tills.retain(|t| t.is_active);
    Ok(tills)
}

/// Registers a new till with the server and bills as it from now on.
#[tauri::command]
pub async fn register_till(app: Shared<'_>, till: DeviceInput) -> Result<Device> {
    let s = app.session()?;
    let device = s.http.register_device(&till).await?;
    s.store.assign_device(&device)?;
    s.sync();
    Ok(device)
}

/// Continues as a till this device has been before, with the server's current bill number.
#[tauri::command]
pub async fn use_till(app: Shared<'_>, id: Uuid) -> Result<Device> {
    let s = app.session()?;
    let device = s.http.list_devices().await?.into_iter().find(|d| d.id == id);
    let device = device.ok_or(Error::NotFound { entity: "till".into(), id: Some(id) })?;
    s.store.assign_device(&device)?;
    s.sync();
    Ok(device)
}

#[tauri::command(async)]
pub fn release_till(app: Shared<'_>) -> Result<()> {
    Ok(app.store()?.release_device()?)
}
