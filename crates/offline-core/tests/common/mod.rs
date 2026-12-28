//! An in-process server with the semantics of the sync contract, plus faults on demand.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Query, State as Shared},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use businessos_domain::{
    gst::{LineInput, Supply, compute_line, document_totals},
    numbering::parse_document_no,
};
use businessos_offline_core::{contracts::sync::*, contracts::*, *};
use chrono::{DateTime, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use uuid::Uuid;

pub const ORG: Uuid = Uuid::from_u128(0xA);
pub const USER: Uuid = Uuid::from_u128(0xB);
pub const TILL: Uuid = Uuid::from_u128(0xC);
pub const MAIN: Uuid = Uuid::from_u128(0x10);
pub const WALKIN: Uuid = Uuid::from_u128(0x20);
/// Gujarat, credit limit 1000, own price list.
pub const ASHA: Uuid = Uuid::from_u128(0x21);
/// Maharashtra, limit not enforced.
pub const MUMBAI: Uuid = Uuid::from_u128(0x22);
/// 118.00 with 18% GST included.
pub const VITAMIN: Uuid = Uuid::from_u128(0x30);
/// 100.50 plus 12% GST; 5 in stock.
pub const PARA: Uuid = Uuid::from_u128(0x31);
pub const MR_LIST: Uuid = Uuid::from_u128(0x40);
pub const ASHA_LIST: Uuid = Uuid::from_u128(0x41);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// Connection dies before the request is processed.
    DropBefore,
    /// The request is processed, then the connection dies.
    DropAfter,
    Status(u16),
    /// The request is processed, then a proxy answers with this status.
    StatusAfter(u16),
    Garbage,
}

pub struct State {
    pub permissions: Vec<String>,
    pub access: HashSet<String>,
    pub refresh: Option<String>,
    /// The token used last, still accepted within the grace period.
    pub spent: Option<String>,
    issued: u32,
    pub refreshes: u32,
    pub epoch: u32,
    pub master: HashMap<(SyncEntity, Uuid), Option<Value>>,
    pub log: Vec<(SyncEntity, Uuid)>,
    pub stock: BTreeMap<(Uuid, Uuid), Decimal>,
    pub devices: Vec<Device>,
    pub verdicts: HashMap<Uuid, MutationResult>,
    /// Record ids in the order they were really applied.
    pub applied: Vec<Uuid>,
    pub payloads: HashMap<Uuid, Value>,
    pub bills: HashSet<String>,
    pub pushes: Vec<Vec<Uuid>>,
    pub reject: HashSet<Uuid>,
    /// What the server makes of the next order.
    pub order_total: Option<Decimal>,
    /// Decide only this many mutations of the next push.
    pub partial: Option<usize>,
    pub faults: VecDeque<(&'static str, Fault)>,
    pub delay: Duration,
    pub pulls: Vec<Option<String>>,
    pub active: u32,
    pub max_active: u32,
}

pub struct Server {
    pub state: Arc<Mutex<State>>,
    pub url: String,
}

pub fn me(permissions: &[String]) -> auth::Me {
    serde_json::from_value(json!({
        "user": {"id": USER, "email": "a@example.com", "full_name": "A", "phone": null, "role_id": USER,
                 "role_name": "Owner", "territory_id": null, "is_active": true, "last_login_at": null},
        "organization": {"id": ORG, "name": "Shop", "legal_name": null, "gstin": null, "state_code": "24",
                 "address": null, "phone": null, "email": null, "currency": "INR", "timezone": "Asia/Kolkata"},
        "permissions": permissions,
    }))
    .unwrap()
}

pub fn customer(
    id: Uuid,
    code: &str,
    name: &str,
    state: &str,
    limit: Option<&str>,
    list: Option<Uuid>,
) -> Value {
    json!({"id": id, "code": code, "name": name, "customer_type": "retailer", "contact_person": null,
        "phone": "+91 98765-43210", "email": null, "gstin": null, "drug_license_no": null, "state_code": state,
        "billing_address": null, "shipping_address": null, "credit_limit": limit, "credit_days": 0,
        "price_list_id": list, "territory_id": null, "status": "approved", "email_opt_in": false,
        "sms_opt_in": false, "whatsapp_opt_in": false, "version": 1, "outstanding": "0",
        "created_at": "2026-04-01T00:00:00Z"})
}

pub fn product(
    id: Uuid,
    name: &str,
    sku: &str,
    barcode: &str,
    price: &str,
    inclusive: bool,
    gst: &str,
) -> Value {
    json!({"variant_id": id, "product_id": id, "sku": sku, "barcode": barcode, "name": name, "brand": null,
        "category_id": null, "hsn_code": "3004", "gst_rate": gst, "unit": "pcs", "track_batches": false,
        "mrp": null, "sale_price": price, "sale_price_includes_tax": inclusive, "is_active": true})
}

impl State {
    fn new() -> Self {
        let mut s = Self {
            permissions: vec!["*".into()],
            access: HashSet::new(),
            refresh: None,
            spent: None,
            issued: 0,
            refreshes: 0,
            epoch: 1,
            master: HashMap::new(),
            log: vec![],
            stock: [((MAIN, VITAMIN), dec!(100)), ((MAIN, PARA), dec!(5))].into(),
            devices: vec![Device {
                id: TILL,
                code: "P01".into(),
                name: "Till".into(),
                warehouse_id: Some(MAIN),
                is_active: true,
                fiscal_year: "26-27".into(),
                last_invoice_serial: 41,
            }],
            verdicts: HashMap::new(),
            applied: vec![],
            payloads: HashMap::new(),
            bills: HashSet::new(),
            pushes: vec![],
            reject: HashSet::new(),
            order_total: None,
            partial: None,
            faults: VecDeque::new(),
            delay: Duration::ZERO,
            pulls: vec![],
            active: 0,
            max_active: 0,
        };
        use SyncEntity::*;
        s.put(
            Warehouse,
            MAIN,
            json!({"id": MAIN, "code": "MAIN", "name": "Main", "state_code": "24",
            "address": null, "is_default": true, "is_active": true}),
        );
        s.put(Customer, WALKIN, customer(WALKIN, "WALKIN", "Walk-in customer", "24", Some("0"), None));
        s.put(Customer, ASHA, customer(ASHA, "C00001", "Asha Medical", "24", Some("1000"), Some(ASHA_LIST)));
        s.put(Customer, MUMBAI, customer(MUMBAI, "C00002", "Mumbai Traders", "27", None, None));
        s.put(
            CatalogItem,
            VITAMIN,
            product(VITAMIN, "Vitamin C 60 capsules", "VIT-C-60", "8901", "118", true, "18"),
        );
        s.put(
            CatalogItem,
            PARA,
            product(PARA, "Paracetamol 500 mg", "PAR-500", "8902", "100.50", false, "12"),
        );
        for (id, name, channel) in [(MR_LIST, "MR", json!("mr")), (ASHA_LIST, "Asha", Value::Null)] {
            s.put(
                PriceList,
                id,
                json!({"id": id, "name": name, "channel": channel, "prices_include_tax": false,
                "is_active": true, "item_count": 1}),
            );
        }
        for (n, list, min, price) in [(1u128, MR_LIST, "1", "90"), (2, ASHA_LIST, "10", "80.25")] {
            let id = Uuid::from_u128(0x50 + n);
            s.put(
                PriceListItem,
                id,
                json!({"id": id, "price_list_id": list, "variant_id": PARA, "sku": "PAR-500",
                "name": "Paracetamol 500 mg", "min_qty": min, "price": price}),
            );
        }
        s
    }

    pub fn put(&mut self, e: SyncEntity, id: Uuid, v: Value) {
        self.master.insert((e, id), Some(v));
        self.log.push((e, id));
    }
    pub fn delete(&mut self, e: SyncEntity, id: Uuid) {
        self.master.insert((e, id), None);
        self.log.push((e, id));
    }
    /// The database was restored from a backup that lacks `lost`.
    pub fn restore(&mut self, lost: &[(SyncEntity, Uuid)]) {
        self.epoch += 1;
        self.master.retain(|k, v| v.is_some() && !lost.contains(k));
        let mut log: Vec<_> = self.master.keys().copied().collect();
        log.sort_by_key(|(e, id)| (e.as_str(), *id));
        self.log = log;
    }

    pub fn session(&mut self) -> auth::SessionResponse {
        self.issued += 1;
        let (a, r) = (format!("access-{}", self.issued), format!("refresh-{}", self.issued));
        self.access.insert(a.clone());
        self.refresh = Some(r.clone());
        auth::SessionResponse {
            access_token: a,
            expires_at: Utc::now(),
            refresh_token: Some(r),
            me: me(&self.permissions),
        }
    }

    /// A ledger posting re-sends the customer.
    pub fn post(&mut self, customer: Uuid, amount: Decimal) {
        let mut v = self.master[&(SyncEntity::Customer, customer)].clone().unwrap();
        let old: Decimal = v["outstanding"].as_str().unwrap().parse().unwrap();
        v["outstanding"] = (old + amount).to_string().into();
        self.put(SyncEntity::Customer, customer, v);
    }

    fn decide(&mut self, m: &Mutation) -> MutationResult {
        let id: Uuid = serde_json::from_value(m.payload["id"].clone()).unwrap();
        let mut result = MutationResult {
            id: m.id,
            status: MutationStatus::Applied,
            record_id: Some(id),
            document_no: None,
            grand_total: None,
            error_code: None,
            error_message: None,
            warnings: vec![],
        };
        match self.apply(id, m) {
            Ok(no) => {
                result.document_no = no;
                result.grand_total = match m.kind {
                    MutationKind::OrderCreate => self.order_total.take(),
                    MutationKind::PosSaleCreate => {
                        serde_json::from_value(m.payload["offline"]["grand_total"].clone()).unwrap()
                    }
                    _ => None,
                };
                self.applied.push(id);
                self.payloads.insert(id, m.payload.clone());
            }
            Err((code, message)) => {
                result.status = MutationStatus::Rejected;
                result.record_id = None;
                result.error_code = Some(code.into());
                result.error_message = Some(message);
            }
        }
        result
    }

    fn apply(&mut self, id: Uuid, m: &Mutation) -> Result<Option<String>, (&'static str, String)> {
        if self.reject.contains(&id) {
            return Err(("VALIDATION_FAILED", "refused by test".into()));
        }
        assert!(!self.applied.contains(&id), "record {id} applied twice");
        let known = |s: &Self, c: Uuid| {
            s.master.get(&(SyncEntity::Customer, c)).is_some_and(|v| v.is_some()).then_some(())
        };
        let missing = ("NOT_FOUND", "customer not found".to_owned());
        let p = m.payload.clone();
        let bad = |e: serde_json::Error| ("VALIDATION_FAILED", e.to_string());
        match m.kind {
            MutationKind::CustomerCreate => {
                let c: NewCustomer = serde_json::from_value(p).map_err(bad)?;
                let v = customer(id, "C00099", &c.customer.name, &c.customer.state_code, Some("0"), None);
                self.put(SyncEntity::Customer, id, v);
                Ok(None)
            }
            MutationKind::OrderCreate => {
                let o: sales::OrderInput = serde_json::from_value(p).map_err(bad)?;
                known(self, o.customer_id).ok_or(missing)?;
                Ok(Some(format!("SO/26-27/{:06}", self.applied.len() + 1)))
            }
            MutationKind::PaymentCreate => {
                let o: finance::PaymentInput = serde_json::from_value(p).map_err(bad)?;
                known(self, o.party_id).ok_or(missing)?;
                self.post(o.party_id, -o.amount);
                Ok(Some("RCT/26-27/000001".into()))
            }
            MutationKind::VisitCreate => {
                let o: VisitInput = serde_json::from_value(p).map_err(bad)?;
                known(self, o.customer_id).ok_or(missing)?;
                Ok(None)
            }
            MutationKind::PosSaleCreate => {
                let s: sales::PosSaleInput = serde_json::from_value(p).map_err(bad)?;
                if let Some(c) = s.customer_id {
                    known(self, c).ok_or(missing)?;
                }
                let bill = s.offline.expect("offline bill");
                let lines: Vec<_> = s
                    .items
                    .iter()
                    .map(|i| {
                        let item = self.master[&(SyncEntity::CatalogItem, i.variant_id)].as_ref().unwrap();
                        let line = LineInput {
                            quantity: i.quantity,
                            unit_price: i.unit_price.expect("price"),
                            price_includes_tax: i.price_includes_tax.expect("tax flag"),
                            discount_percent: i.discount_percent,
                            gst_rate: item["gst_rate"].as_str().unwrap().parse().unwrap(),
                        };
                        compute_line(&line, Supply::IntraState).unwrap()
                    })
                    .collect();
                if document_totals(&lines).grand_total != bill.grand_total {
                    return Err(("VALIDATION_FAILED", "total mismatch".into()));
                }
                let device = self.devices.iter_mut().find(|d| d.id == bill.device_id).expect("till");
                let date = bill.billed_at.with_timezone(&chrono_tz::Asia::Kolkata).date_naive();
                let serial = parse_document_no(&bill.invoice_no, &device.code, date).expect("bill number");
                if !self.bills.insert(bill.invoice_no.clone()) {
                    return Err(("DUPLICATE", bill.invoice_no));
                }
                device.last_invoice_serial = device.last_invoice_serial.max(serial);
                for i in &s.items {
                    *self.stock.entry((s.warehouse_id.unwrap(), i.variant_id)).or_default() -= i.quantity;
                }
                let paid: Decimal = s.tenders.iter().map(|t| t.amount).sum();
                if let Some(c) = s.customer_id.filter(|_| paid < bill.grand_total) {
                    self.post(c, bill.grand_total - paid);
                }
                Ok(Some(bill.invoice_no))
            }
        }
    }
}

fn error(status: u16, code: &str) -> Response {
    let body = json!({"error": {"code": code, "message": "test"}});
    (StatusCode::from_u16(status).unwrap(), Json(body)).into_response()
}

type S = Arc<Mutex<State>>;

async fn handle(
    Shared(s): Shared<S>,
    uri: Uri,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let path = uri.path().strip_prefix("/api/v1").unwrap().to_owned();
    let (delay, fault) = {
        let mut s = s.lock().unwrap();
        s.active += 1;
        s.max_active = s.max_active.max(s.active);
        let i = s.faults.iter().position(|(p, _)| path.starts_with(p));
        (s.delay, i.and_then(|i| s.faults.remove(i)).map(|f| f.1))
    };
    tokio::time::sleep(delay).await;
    let mut s = s.lock().unwrap();
    s.active -= 1;
    // Unwinds without a message; hyper then closes the connection.
    let cut = || -> Response { std::panic::resume_unwind(Box::new(())) };
    match fault {
        Some(Fault::DropBefore) => {
            drop(s);
            return cut();
        }
        Some(Fault::Status(c)) => return error(c, "INTERNAL"),
        Some(Fault::Garbage) => return "<html>captive portal</html>".into_response(),
        _ => {}
    }
    let r = respond(&mut s, &path, &headers, &q, &body);
    drop(s);
    match fault {
        Some(Fault::DropAfter) => cut(),
        Some(Fault::StatusAfter(c)) => error(c, "INTERNAL"),
        _ => r,
    }
}

fn respond(s: &mut State, path: &str, h: &HeaderMap, q: &HashMap<String, String>, body: &[u8]) -> Response {
    assert_eq!(h.get("x-client-type").unwrap(), "native");
    if path == "/auth/login" {
        return Json(s.session()).into_response();
    }
    if path == "/auth/refresh" {
        s.refreshes += 1;
        let b: auth::RefreshRequest = serde_json::from_slice(body).unwrap();
        let graced = b.refresh_token.is_some() && b.refresh_token == s.spent;
        if b.refresh_token.is_none() || (b.refresh_token != s.refresh && !graced) {
            return error(401, "UNAUTHORIZED");
        }
        s.spent = b.refresh_token;
        return Json(s.session()).into_response();
    }
    let bearer = h.get("authorization").and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if !bearer.is_some_and(|b| s.access.contains(b)) {
        return error(401, "UNAUTHORIZED");
    }
    match path {
        "/sync/push" => {
            let r: PushRequest = serde_json::from_slice(body).unwrap();
            assert!(r.mutations.len() <= 100);
            s.pushes.push(r.mutations.iter().map(|m| m.id).collect());
            let n = s.partial.take().unwrap_or(usize::MAX);
            let results = r
                .mutations
                .iter()
                .take(n)
                .map(|m| {
                    if let Some(v) = s.verdicts.get(&m.id) {
                        return v.clone();
                    }
                    let v = s.decide(m);
                    s.verdicts.insert(m.id, v.clone());
                    v
                })
                .collect();
            Json(PushResponse { results }).into_response()
        }
        "/sync/pull" => {
            s.pulls.push(q.get("cursor").cloned());
            let limit: usize = q["limit"].parse().unwrap();
            let start: usize = match q.get("cursor").map(|c| c.split_once(':').unwrap()) {
                None => 0,
                Some((e, _)) if e != s.epoch.to_string() => return error(409, "SYNC_RESET"),
                Some((_, n)) => n.parse().unwrap(),
            };
            let end = (start + limit).min(s.log.len());
            let mut changes: Vec<Value> = s.log[start..end]
                .iter()
                .map(|k| {
                    let data = s.master.get(k).cloned().flatten();
                    json!({"entity": k.0.as_str(), "id": k.1, "deleted": data.is_none(), "data": data})
                })
                .collect();
            changes.push(json!({"entity": "added_later", "id": ORG, "deleted": false, "data": {}}));
            let cursor = format!("{}:{end}", s.epoch);
            Json(json!({"cursor": cursor, "has_more": end < s.log.len(), "changes": changes})).into_response()
        }
        "/sync/stock" => {
            let levels: Vec<_> = s
                .stock
                .iter()
                .filter(|((w, _), _)| q.get("warehouse_id").is_none_or(|x| *x == w.to_string()))
                .map(|((w, v), a)| StockLevel { warehouse_id: *w, variant_id: *v, available: *a })
                .collect();
            Json(levels).into_response()
        }
        "/sync/devices" => Json(s.devices.clone()).into_response(),
        _ => error(404, "NOT_FOUND"),
    }
}

impl Server {
    pub async fn start() -> Self {
        let state = Arc::new(Mutex::new(State::new()));
        let route = get(handle).merge(post(handle));
        let app = Router::new().route("/api/v1/{*path}", route).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { state, url }
    }
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    pub fn fault(&self, path: &'static str, fault: Fault) {
        self.lock().faults.push_back((path, fault));
    }
}

pub fn at(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

/// One installation of the app: its directory, key, clock and session survive `reopen`.
pub struct App {
    pub dir: PathBuf,
    pub key: StoreKey,
    pub now: Arc<Mutex<DateTime<Utc>>>,
    pub http: Arc<HttpTransport>,
    pub tokens: Arc<MemoryTokenStore>,
    pub store: Arc<Store>,
    pub engine: Arc<SyncEngine>,
}

pub fn config() -> SyncConfig {
    SyncConfig {
        page_size: 4,
        interval: Duration::from_secs(3600),
        min_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(100),
    }
}

impl App {
    pub async fn new(server: &Server, dir: PathBuf) -> Self {
        let tokens = Arc::new(MemoryTokenStore::default());
        let http = Arc::new(HttpTransport::new(&server.url, tokens.clone(), HttpOptions::default()).unwrap());
        let me = http.login("a@example.com", "secret").await.unwrap();
        let now = Arc::new(Mutex::new(at("2026-12-28T10:00:00Z")));
        let key = StoreKey::new([7; 32]);
        let store = open(&dir, &http, &key, &now);
        store.save_profile(&me).unwrap();
        let engine = Arc::new(SyncEngine::new(store.clone(), http.clone(), config()).unwrap());
        Self { dir, key, now, http, tokens, store, engine }
    }

    /// Synced once and billing as P01.
    pub async fn ready(server: &Server, dir: PathBuf) -> Self {
        let app = Self::new(server, dir).await;
        app.engine.sync_now().await.unwrap();
        app.store.assign_device(&app.http.devices().await.unwrap()[0]).unwrap();
        app
    }

    /// As after a crash: a fresh connection to the same file.
    pub fn reopen(&mut self) {
        self.store.close();
        self.store = open(&self.dir, &self.http, &self.key, &self.now);
        self.engine = Arc::new(SyncEngine::new(self.store.clone(), self.http.clone(), config()).unwrap());
    }

    pub fn set_now(&self, t: &str) {
        *self.now.lock().unwrap() = at(t);
    }

    pub fn sell(&self, variant: Uuid, quantity: Decimal) -> LocalDocument {
        let items = vec![item(variant, quantity)];
        let total = self.store.quote_pos(None, None, &items).unwrap().totals.grand_total;
        self.store.create_pos_sale(sale(None, items, total)).unwrap()
    }

    pub fn stock(&self, variant: Uuid) -> Decimal {
        self.store.available_stock(MAIN, variant).unwrap()
    }
}

fn open(
    dir: &std::path::Path,
    http: &HttpTransport,
    key: &StoreKey,
    now: &Arc<Mutex<DateTime<Utc>>>,
) -> Arc<Store> {
    let now = now.clone();
    let identity = http.identity().unwrap().unwrap();
    Arc::new(Store::open_with_clock(dir, identity, key, Arc::new(move || *now.lock().unwrap())).unwrap())
}

pub fn item(variant_id: Uuid, quantity: Decimal) -> sales::OrderItemInput {
    sales::OrderItemInput {
        variant_id,
        quantity,
        unit_price: None,
        price_includes_tax: None,
        discount_percent: Decimal::ZERO,
    }
}

pub fn cash(amount: Decimal) -> sales::PosTender {
    sales::PosTender { method: finance::PaymentMethod::Cash, amount, reference: None }
}

pub fn sale(
    customer_id: Option<Uuid>,
    items: Vec<sales::OrderItemInput>,
    paid: Decimal,
) -> sales::PosSaleInput {
    let tenders = if paid.is_zero() { vec![] } else { vec![cash(paid)] };
    sales::PosSaleInput { id: Uuid::now_v7(), customer_id, warehouse_id: None, items, tenders, offline: None }
}

pub fn order(customer_id: Uuid, items: Vec<sales::OrderItemInput>) -> sales::OrderInput {
    sales::OrderInput {
        id: Some(Uuid::now_v7()),
        channel: Channel::Mr,
        customer_id,
        warehouse_id: None,
        notes: None,
        external_ref: None,
        ordered_at: None,
        items,
    }
}

pub fn payment(party_id: Uuid, amount: Decimal) -> finance::PaymentInput {
    finance::PaymentInput {
        id: Some(Uuid::now_v7()),
        direction: finance::PaymentDirection::In,
        party_id,
        method: finance::PaymentMethod::Upi,
        amount,
        reference: None,
        notes: None,
        paid_at: None,
        allocations: None,
    }
}

pub fn visit(customer_id: Uuid) -> VisitInput {
    VisitInput {
        id: Some(Uuid::now_v7()),
        customer_id,
        visited_at: at("2026-12-28T09:00:00Z"),
        latitude: None,
        longitude: None,
        purpose: "Detailing".into(),
        outcome: None,
        notes: None,
        next_visit_date: None,
        order_id: None,
    }
}

pub fn new_customer(name: &str) -> NewCustomer {
    serde_json::from_value(
        json!({"id": Uuid::now_v7(), "name": name, "customer_type": "doctor", "state_code": "24",
        "credit_days": 0, "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}),
    )
    .unwrap()
}
