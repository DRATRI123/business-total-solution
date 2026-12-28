//! QA: the real client (`HttpTransport`, `SyncEngine`, encrypted `Store`) against the real server
//! (`businessos-server` on a TCP port with PostgreSQL). Nothing here is simulated except the network,
//! which a small proxy can cut. Needs DATABASE_URL.

use std::{
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use businessos_offline_core::{contracts::sync::*, contracts::*, *};
use businessos_server::{AppState, app, config::Config, db::Db};
use chrono::{DateTime, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

/// Forwards TCP. While `lose` is above zero, a push reaches the server but its answer does not come back.
async fn proxy(server: SocketAddr, lose: Arc<AtomicUsize>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let lose = lose.clone();
            tokio::spawn(async move {
                let Ok(mut upstream) = TcpStream::connect(server).await else { return };
                let (mut a, mut b) = (vec![0; 65536], vec![0; 65536]);
                let mut cut = false;
                loop {
                    tokio::select! {
                        n = client.read(&mut a) => {
                            let Ok(n @ 1..) = n else { return };
                            if a[..n].starts_with(b"POST /api/v1/sync/push")
                                && lose.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1)).is_ok()
                            {
                                cut = true;
                            }
                            if upstream.write_all(&a[..n]).await.is_err() { return }
                        }
                        n = upstream.read(&mut b) => {
                            let Ok(n @ 1..) = n else { return };
                            if cut || client.write_all(&b[..n]).await.is_err() { return }
                        }
                    }
                }
            });
        }
    });
    addr
}

struct Erp {
    pool: PgPool,
    url: String,
    lose: Arc<AtomicUsize>,
    owner: HttpTransport,
    org: Uuid,
}

impl Erp {
    async fn start(pool: PgPool) -> Self {
        let config = Config {
            database_url: String::new(),
            bind: String::new(),
            jwt_secret: "test-secret-test-secret-test-secret".into(),
            allowed_origins: vec![],
            secure_cookies: true,
            allow_signup: true,
            trust_proxy: false,
            db_max_connections: 5,
        };
        let router = app(AppState::new(Db::new(pool.clone()), config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        let lose = Arc::new(AtomicUsize::new(0));
        let url = format!("http://{}", proxy(addr, lose.clone()).await);
        let body = json!({"organization_name": "Shop", "state_code": "24", "gstin": gstin24(), "full_name": "Owner",
            "email": "owner@example.com", "password": PASSWORD});
        let res = reqwest::Client::new()
            .post(format!("{url}/api/v1/auth/register"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 201, "{}", res.text().await.unwrap());
        let owner =
            HttpTransport::new(&url, Arc::new(MemoryTokenStore::default()), HttpOptions::default()).unwrap();
        let org = owner.login("owner@example.com", PASSWORD).await.unwrap().organization.id;
        Self { pool, url, lose, owner, org }
    }
    async fn get(&self, path: &str) -> Value {
        self.owner
            .call(reqwest::Method::GET, path, &[], None::<&()>)
            .await
            .unwrap_or_else(|e| panic!("{path}: {e}"))
    }
    async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        self.owner.call(method, path, &[], Some(&body)).await.unwrap_or_else(|e| panic!("{path}: {e:?}"))
    }
    async fn post(&self, path: &str, body: Value) -> Value {
        self.send(reqwest::Method::POST, path, body).await
    }
    async fn product(&self, name: &str, gst: &str, price: &str, incl: bool) -> Uuid {
        let p = self.post("/products", product(name, gst, price, incl)).await;
        id(&p["variants"][0]["id"])
    }
    async fn customer(&self, name: &str, state: &str, limit: Option<&str>) -> Uuid {
        id(&self.post("/customers", customer(name, state, limit, "approved", None)).await["id"])
    }
    /// `/stock/adjustments` needs a header the client's `call` cannot set, so stock comes in through a receipt.
    async fn stock(&self, lines: &[(Uuid, &str, &str)]) {
        let s =
            self.post("/suppliers", json!({"name": "Supplier", "state_code": "24", "credit_days": 0})).await;
        let items: Vec<_> =
            lines.iter().map(|(v, q, c)| json!({"variant_id": v, "quantity": q, "unit_cost": c})).collect();
        let me = self.owner.identity().unwrap().unwrap();
        assert_eq!(me.organization_id, self.org);
        let warehouse = self.get("/warehouses").await[0]["id"].clone();
        let session = reqwest::Client::new()
            .post(format!("{}/api/v1/auth/login", self.url))
            .json(&json!({"email": "owner@example.com", "password": PASSWORD}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let res = reqwest::Client::new().post(format!("{}/api/v1/goods-receipts", self.url))
            .bearer_auth(session["access_token"].as_str().unwrap()).header("idempotency-key", Uuid::now_v7().to_string())
            .json(&json!({"supplier_id": s["id"], "warehouse_id": warehouse, "supplier_invoice_no": Uuid::now_v7().simple().to_string()[..20],
                "supplier_invoice_date": "2026-04-02", "items": items})).send().await.unwrap();
        assert_eq!(res.status(), 201, "{}", res.text().await.unwrap());
    }
    /// A new user with one of the default roles; returns the email.
    async fn user(&self, role: &str) -> String {
        let roles = self.get("/roles").await;
        let role = roles.as_array().unwrap().iter().find(|r| r["name"] == role).unwrap()["id"].clone();
        let email = format!("{}@example.com", Uuid::now_v7());
        self.post("/users", json!({"email": email, "full_name": "U", "password": PASSWORD, "role_id": role}))
            .await;
        email
    }
    async fn count(&self, sql: &'static str) -> i64 {
        let mut tx = Db::new(self.pool.clone()).tenant(self.org).await.unwrap();
        sqlx::query_scalar(sql).fetch_one(&mut *tx).await.unwrap()
    }
}

fn id(v: &Value) -> Uuid {
    v.as_str().unwrap_or_else(|| panic!("no id: {v}")).parse().unwrap()
}
fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("no decimal: {v}")).parse().unwrap()
}
fn product(name: &str, gst: &str, price: &str, incl: bool) -> Value {
    json!({"name": name, "hsn_code": "3004", "gst_rate": gst, "unit": "pcs", "track_batches": false, "is_active": true,
        "variants": [{"sku": name, "barcode": format!("890{name}"), "name": "", "sale_price": price, "sale_price_includes_tax": incl,
            "purchase_price": "1", "reorder_level": "0", "is_active": true}]})
}
fn customer(name: &str, state: &str, limit: Option<&str>, status: &str, version: Option<i64>) -> Value {
    json!({"code": name, "name": name, "customer_type": "retailer", "state_code": state, "credit_limit": limit, "credit_days": 0,
        "status": status, "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false, "version": version})
}

struct Phone {
    http: Arc<HttpTransport>,
    store: Arc<Store>,
    engine: Arc<SyncEngine>,
    tokens: Arc<MemoryTokenStore>,
}

impl Phone {
    async fn new(erp: &Erp, dir: &Path, email: &str) -> Self {
        let tokens = Arc::new(MemoryTokenStore::default());
        let http = Arc::new(HttpTransport::new(&erp.url, tokens.clone(), HttpOptions::default()).unwrap());
        let me = http.login(email, PASSWORD).await.unwrap();
        let identity = http.identity().unwrap().unwrap();
        let store = Arc::new(Store::open(dir, identity, &StoreKey::new([7; 32])).unwrap());
        store.save_profile(&me).unwrap();
        let config = SyncConfig { page_size: 7, interval: Duration::from_millis(200), ..Default::default() };
        let engine = Arc::new(SyncEngine::new(store.clone(), http.clone(), config).unwrap());
        Self { http, store, engine, tokens }
    }
    async fn sync(&self) -> SyncReport {
        self.engine.sync_now().await.unwrap_or_else(|e| panic!("sync: {e:?}"))
    }
    async fn till(&self) -> Device {
        let d = self
            .http
            .register_device(&DeviceInput { name: "Till".into(), warehouse_id: None })
            .await
            .unwrap();
        self.store.assign_device(&d).unwrap();
        d
    }
    fn sell(&self, to: Option<Uuid>, items: Vec<sales::OrderItemInput>, unpaid: Decimal) -> LocalDocument {
        let total = self.store.quote_pos(to, None, &items).unwrap().totals.grand_total - unpaid;
        let tenders = if total > Decimal::ZERO {
            vec![sales::PosTender { method: finance::PaymentMethod::Cash, amount: total, reference: None }]
        } else {
            vec![]
        };
        let sale = sales::PosSaleInput {
            id: Uuid::now_v7(),
            customer_id: to,
            warehouse_id: None,
            items,
            tenders,
            offline: None,
        };
        self.store.create_pos_sale(sale).unwrap()
    }
    fn applied(&self, id: Uuid) -> LocalDocument {
        let doc = self.store.document(id).unwrap();
        assert_eq!(doc.status, DocumentStatus::Applied, "{:?} {:?}", doc.error_code, doc.error_message);
        assert!(!doc.total_differs, "{:?} here, {:?} on the server", doc.grand_total, doc.server_total);
        doc
    }
    /// Everything the server would send a new device is what this device holds. Changes are delivered
    /// once no older write transaction is open anywhere in the database cluster, so it may take a few syncs.
    async fn assert_mirrors(&self) {
        let mut difference = None;
        for _ in 0..50 {
            self.sync().await;
            difference = self.difference().await;
            if difference.is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("(entity, here, server): {difference:#?}");
    }
    async fn difference(&self) -> Option<(String, Value, Value)> {
        let mut cursor = None;
        loop {
            let page = self.http.pull(cursor.as_deref(), 1000).await.unwrap();
            for c in page.changes {
                let server = c.data.filter(|_| !c.deleted).unwrap_or(Value::Null);
                let here = match c.entity {
                    SyncEntity::CatalogItem => serde_json::to_value(self.store.catalog_item(c.id).ok()),
                    SyncEntity::Customer => match self.store.customer(c.id) {
                        Ok(l) if l.estimated_outstanding != d(&server["outstanding"]) => {
                            return Some(("balance".into(), json!(l.estimated_outstanding), server));
                        }
                        l => serde_json::to_value(l.ok().map(|l| l.customer)),
                    },
                    SyncEntity::Warehouse => {
                        serde_json::to_value(self.store.warehouses().unwrap().iter().find(|w| w.id == c.id))
                    }
                    _ => continue,
                }
                .unwrap();
                if here != server {
                    return Some((format!("{:?}", c.entity), here, server));
                }
            }
            cursor = Some(page.cursor);
            if !page.has_more {
                break;
            }
        }
        for l in self.http.stock(None).await.unwrap() {
            let here = self.store.available_stock(l.warehouse_id, l.variant_id).unwrap();
            if here != l.available {
                return Some(("stock".into(), json!(here), json!(l.available)));
            }
        }
        None
    }
}

fn item(variant_id: Uuid, quantity: Decimal) -> sales::OrderItemInput {
    sales::OrderItemInput {
        variant_id,
        quantity,
        unit_price: None,
        price_includes_tax: None,
        discount_percent: Decimal::ZERO,
        gst_rate: None,
    }
}
fn order(customer_id: Uuid, items: Vec<sales::OrderItemInput>) -> sales::OrderInput {
    sales::OrderInput {
        id: None,
        channel: Channel::Mr,
        customer_id,
        warehouse_id: None,
        notes: Some("urgent".into()),
        external_ref: None,
        ordered_at: None,
        items,
    }
}
fn receipt(party_id: Uuid, amount: Decimal) -> finance::PaymentInput {
    serde_json::from_value(
        json!({"direction": "in", "party_id": party_id, "method": "upi", "amount": amount}),
    )
    .unwrap()
}
fn visit(customer_id: Uuid, order_id: Option<Uuid>) -> VisitInput {
    let now: DateTime<Utc> = Utc::now();
    serde_json::from_value(json!({"customer_id": customer_id, "visited_at": now, "purpose": "Detailing",
        "latitude": "23.0225", "longitude": "72.5714", "order_id": order_id}))
    .unwrap()
}
fn doctor(name: &str) -> NewCustomer {
    serde_json::from_value(json!({"id": Uuid::now_v7(), "name": name, "customer_type": "doctor", "state_code": "27", "credit_days": 0,
        "phone": "+91 98765 43210", "email_opt_in": true, "sms_opt_in": false, "whatsapp_opt_in": false})).unwrap()
}

/// A day in the field and at the counter without a connection, then everything reaches the books.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn offline_day_reaches_the_books(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let (a, b) = (erp.product("A", "12", "100.50", false).await, erp.product("B", "18", "118", true).await);
    erp.stock(&[(a, "50", "60"), (b, "50", "70")]).await;
    let asha = erp.customer("Asha", "24", Some("5000")).await;
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];

    let mr = Phone::new(&erp, dirs[0].path(), &erp.user("Medical Representative").await).await;
    mr.sync().await;
    mr.assert_mirrors().await;
    let new = mr.store.create_customer(doctor("Dr Rao")).unwrap();
    let o = mr.store.create_order(order(new.id, vec![item(a, dec!(2)), item(b, dec!(1.5))])).unwrap();
    let v = mr.store.create_visit(visit(new.id, Some(o.id))).unwrap();
    let p = mr.store.create_payment(receipt(asha, dec!(123.45))).unwrap();
    let r = mr.sync().await;
    assert_eq!((r.applied, r.rejected), (4, 0));
    for doc in [new.id, o.id, v.id, p.id] {
        mr.applied(doc);
    }
    let on_server = erp.get(&format!("/orders/{}", o.id)).await;
    assert_eq!(on_server["order_no"].as_str(), mr.applied(o.id).document_no.as_deref());
    assert_eq!(d(&on_server["totals"]["grand_total"]), o.grand_total.unwrap());
    assert_eq!(on_server["place_of_supply"], "27");
    assert_eq!(
        erp.get(&format!("/visits?customer_id={}", new.id)).await["items"][0]["order_id"],
        json!(o.id)
    );
    mr.assert_mirrors().await;
    assert!(
        !mr.store.customer(new.id).unwrap().customer.code.is_empty(),
        "the server's customer code arrived"
    );

    let counter = Phone::new(&erp, dirs[1].path(), "owner@example.com").await;
    counter.sync().await;
    let till = counter.till().await;
    let cash = counter.sell(None, vec![item(a, dec!(3)), item(b, dec!(1))], Decimal::ZERO);
    let credit = counter.sell(Some(asha), vec![item(b, dec!(2))], dec!(100));
    assert!(cash.document_no.as_ref().unwrap().starts_with(&format!("{}/", till.code)));
    counter.sync().await;
    for doc in [&cash, &credit] {
        let inv = erp.get(&format!("/invoices/{}", doc.id)).await;
        assert_eq!(inv["invoice_no"].as_str(), doc.document_no.as_deref());
        assert_eq!(d(&inv["totals"]["grand_total"]), counter.applied(doc.id).grand_total.unwrap());
    }
    counter.assert_mirrors().await;
    mr.assert_mirrors().await;
    assert_eq!(mr.store.customer(asha).unwrap().customer.outstanding, dec!(100) - dec!(123.45));
    assert_eq!(erp.count("SELECT count(*) FROM (SELECT 1 FROM journal_lines GROUP BY entry_id HAVING sum(debit) <> sum(credit)) x").await, 0);
}

/// The server did the work but the answer was lost: asked again, nothing is done twice.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn lost_answers_do_not_duplicate(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "12", "100", false).await;
    let c = erp.customer("C", "24", None).await;
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    phone.till().await;
    let docs = [
        phone.sell(Some(c), vec![item(a, dec!(1))], dec!(12)),
        phone.store.create_order(order(c, vec![item(a, dec!(1))])).unwrap(),
        phone.store.create_payment(receipt(c, dec!(50))).unwrap(),
        phone.store.create_visit(visit(c, None)).unwrap(),
        phone.store.create_customer(doctor("New")).unwrap(),
    ];
    erp.lose.store(2, Ordering::SeqCst);
    for _ in 0..2 {
        let e = phone.engine.sync_now().await.unwrap_err();
        assert!(matches!(e, Error::Sync(TransportError::Offline { .. })), "{e:?}");
        assert_eq!(phone.engine.status().unwrap().pending, 5);
    }
    assert_eq!(erp.lose.load(Ordering::SeqCst), 0);
    // The server has decided all five already.
    assert_eq!(erp.count("SELECT count(*) FROM sync_mutations").await, 5);
    let r = phone.sync().await;
    assert_eq!((r.applied, r.rejected), (5, 0));
    for doc in &docs {
        phone.applied(doc.id);
    }
    for (sql, n) in [
        ("SELECT count(*) FROM invoices", 1),
        ("SELECT count(*) FROM sales_orders", 2),
        ("SELECT count(*) FROM payments", 2),
        ("SELECT count(*) FROM visits", 1),
        ("SELECT count(*) FROM parties WHERE name = 'New'", 1),
        ("SELECT count(*) FROM stock_movements", 1),
    ] {
        assert_eq!(erp.count(sql).await, n, "{sql}");
    }
    phone.assert_mirrors().await;
}

/// A refusal reaches the user, holds back nothing else, and can be sent again after the cause is gone.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn refusals_can_be_corrected(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "12", "100", false).await;
    let c = erp.post("/customers", customer("C", "24", Some("1000"), "approved", None)).await;
    let cid = id(&c["id"]);
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    let till = phone.till().await;
    let edit = |status, limit, version: &Value| customer("C", "24", limit, status, version.as_i64());
    let path = format!("/customers/{cid}");
    let blocked = erp.send(reqwest::Method::PUT, &path, edit("blocked", Some("1000"), &c["version"])).await;
    // An order may wait for approval of its customer; a bill may not. The receipt names no real invoice.
    let o = phone.store.create_order(order(cid, vec![item(a, dec!(1))])).unwrap();
    let wrong = finance::AllocationInput { invoice_id: Uuid::now_v7(), amount: dec!(5) };
    let paid = finance::PaymentInput { allocations: Some(vec![wrong]), ..receipt(cid, dec!(5)) };
    let paid = phone.store.create_payment(paid).unwrap();
    let bill = phone.sell(Some(cid), vec![item(a, dec!(1))], dec!(100));
    let other = phone.sell(None, vec![item(a, dec!(1))], Decimal::ZERO);
    let r = phone.sync().await;
    assert_eq!((r.applied, r.rejected), (2, 2));
    phone.applied(o.id);
    phone.applied(other.id);
    for (id, code) in [(paid.id, "VALIDATION_FAILED"), (bill.id, "CUSTOMER_NOT_APPROVED")] {
        let doc = phone.store.document(id).unwrap();
        assert_eq!((doc.status, doc.error_code.as_deref()), (DocumentStatus::Rejected, Some(code)));
    }
    assert_eq!(erp.get("/sync/rejected").await["total"], 2);

    // Sending it again while nothing has changed is refused again, not stuck.
    phone.store.retry(bill.id, None).unwrap();
    assert_eq!(phone.sync().await.rejected, 1);
    erp.send(reqwest::Method::PUT, &path, edit("approved", Some("1000"), &blocked["version"])).await;
    phone.sync().await;
    phone.store.retry(bill.id, None).unwrap();
    phone.store.retry(paid.id, Some(Draft::Payment(receipt(cid, dec!(5))))).unwrap();
    assert_eq!(phone.sync().await.applied, 2);
    phone.applied(paid.id);
    assert_eq!(phone.applied(bill.id).document_no, bill.document_no, "the printed number stands");
    phone.assert_mirrors().await;
    let next = phone.sell(None, vec![item(a, dec!(1))], Decimal::ZERO);
    assert!(next.document_no.unwrap().ends_with("/000003"));
    phone.sync().await;
    assert_eq!(
        phone
            .http
            .list_devices()
            .await
            .unwrap()
            .iter()
            .find(|d| d.id == till.id)
            .unwrap()
            .last_invoice_serial,
        3
    );
}

/// The database was restored from a backup: the cursor is refused, everything is fetched again.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_restored_server_is_followed(pool: PgPool) {
    let erp = Erp::start(pool.clone()).await;
    let (a, b) = (erp.product("A", "12", "100", false).await, erp.product("B", "5", "10", false).await);
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    phone.till().await;
    let waiting = phone.sell(None, vec![item(a, dec!(1))], Decimal::ZERO);
    // What restore.sh does after pg_restore, on a backup that never had product B.
    let mut tx = Db::new(pool.clone()).tenant(erp.org).await.unwrap();
    for sql in ["DELETE FROM sync_changes WHERE entity_id = $1", "DELETE FROM product_variants WHERE id = $1"]
    {
        sqlx::query(sql).bind(b).execute(&mut *tx).await.unwrap();
    }
    sqlx::query("DELETE FROM sync_changes WHERE entity_id = $1").bind(b).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    sqlx::query("UPDATE sync_epoch SET epoch = gen_random_uuid()").execute(&pool).await.unwrap();
    let r = phone.sync().await;
    assert!(r.reset && r.applied == 1, "{r:?}");
    phone.applied(waiting.id);
    assert!(phone.store.catalog_item(b).is_err(), "gone from the server, gone here");
    phone.assert_mirrors().await;
    assert!(!phone.sync().await.reset);
}

/// Bill numbers go on where they stopped: after a wipe here, and after a reinstall elsewhere.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn bill_numbers_continue(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "12", "100", false).await;
    let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = || vec![item(a, dec!(1))];
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    let till = phone.till().await;
    phone.sell(None, one(), Decimal::ZERO);
    phone.sell(None, one(), Decimal::ZERO);
    phone.sync().await;
    phone.sell(None, one(), Decimal::ZERO); // 3, printed but never sent
    phone.store.wipe(true).unwrap();

    let again = Phone::new(&erp, dir.path(), "owner@example.com").await;
    again.sync().await;
    let device = again.http.list_devices().await.unwrap().into_iter().find(|d| d.id == till.id).unwrap();
    assert_eq!(device.last_invoice_serial, 2);
    again.store.assign_device(&device).unwrap();
    let four = again.sell(None, one(), Decimal::ZERO);
    assert!(four.document_no.unwrap().ends_with("/000004"));
    again.sync().await;

    let new = Phone::new(&erp, elsewhere.path(), "owner@example.com").await;
    new.sync().await;
    let device = new.http.list_devices().await.unwrap().into_iter().find(|d| d.id == till.id).unwrap();
    new.store.assign_device(&device).unwrap();
    let five = new.sell(None, one(), Decimal::ZERO);
    assert!(five.document_no.as_ref().unwrap().ends_with("/000005"));
    new.sync().await;
    new.applied(five.id);

    // A till switched off at the office stops billing after the next sync.
    erp.send(
        reqwest::Method::PUT,
        &format!("/sync/devices/{}", till.id),
        json!({"name": "Till", "warehouse_id": null, "is_active": false}),
    )
    .await;
    new.sync().await;
    assert!(!new.store.device().unwrap().unwrap().is_active);
}

/// Both sides compute the same totals: price lists, discounts, tax inside and outside, other states.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn both_sides_agree_on_every_total(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let mut variants = vec![];
    for (n, (gst, price, incl)) in [
        ("12", "100.505", false),
        ("18", "0.99", true),
        ("5", "33.3333", false),
        ("0", "7", false),
        ("28", "1234.5678", true),
    ]
    .into_iter()
    .enumerate()
    {
        variants.push(erp.product(&format!("P{n}"), gst, price, incl).await);
    }
    let special = erp
        .post("/price-lists", json!({"name": "Special", "prices_include_tax": true, "is_active": true}))
        .await;
    let counter = erp
        .post(
            "/price-lists",
            json!({"name": "Counter", "channel": "pos", "prices_include_tax": false, "is_active": true}),
        )
        .await;
    for (list, items) in [
        (
            &special,
            json!([{"variant_id": variants[0], "min_qty": "1", "price": "99.95"}, {"variant_id": variants[0], "min_qty": "10", "price": "88.8888"},
            {"variant_id": variants[2], "min_qty": "2.5", "price": "30"}]),
        ),
        (&counter, json!([{"variant_id": variants[3], "min_qty": "1", "price": "6.6666"}])),
    ] {
        erp.send(
            reqwest::Method::PUT,
            &format!("/price-lists/{}/items", list["id"].as_str().unwrap()),
            json!({"items": items}),
        )
        .await;
    }
    let mut customers = vec![None];
    for (name, state, list) in
        [("Home", "24", None), ("Away", "27", Some(&special)), ("Listed", "24", Some(&special))]
    {
        let mut c = customer(name, state, None, "approved", None);
        c["price_list_id"] = list.map_or(Value::Null, |l| l["id"].clone());
        customers.push(Some(id(&erp.post("/customers", c).await["id"])));
    }
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    phone.till().await;
    let quantities = [dec!(1), dec!(0.333), dec!(2.5), dec!(10), dec!(17.125)];
    let discounts = [dec!(0), dec!(7.5), dec!(33.333), dec!(100)];
    let mut ids = vec![];
    for n in 0..120usize {
        let items = (0..1 + n % 4)
            .map(|k| sales::OrderItemInput {
                discount_percent: discounts[(n / 3 + k) % 4],
                ..item(variants[(n + k * 3) % 5], quantities[(n + k) % 5])
            })
            .collect::<Vec<_>>();
        let to = customers[n % 4];
        let doc = match to {
            Some(c) if n % 3 == 0 => phone.store.create_order(order(c, items)).unwrap(),
            _ => phone.sell(to, items, Decimal::ZERO),
        };
        ids.push(doc.id);
    }
    let r = phone.sync().await;
    assert_eq!(
        (r.applied, r.rejected),
        (120, 0),
        "{:?}",
        phone
            .store
            .documents(&DocumentFilter { status: Some(DocumentStatus::Rejected), ..Default::default() })
            .unwrap()
            .iter()
            .map(|d| d.error_message.clone())
            .collect::<Vec<_>>()
    );
    for id in ids {
        phone.applied(id);
    }
    phone.assert_mirrors().await;
}

/// An expired access token is renewed in the middle of a sync; a revoked session asks to sign in again
/// and loses nothing.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn sessions_are_renewed(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let c = erp.customer("C", "24", None).await;
    let email = erp.user("Medical Representative").await;
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), &email).await;
    phone.sync().await;
    let mut t = phone.tokens.load().unwrap().unwrap();
    t.access_token.push('x');
    phone.tokens.save(&t).unwrap();
    // As after a restart of the app.
    let http = Arc::new(HttpTransport::new(&erp.url, phone.tokens.clone(), HttpOptions::default()).unwrap());
    let engine = SyncEngine::new(phone.store.clone(), http.clone(), SyncConfig::default()).unwrap();
    let v = phone.store.create_visit(visit(c, None)).unwrap();
    engine.sync_now().await.unwrap();
    phone.applied(v.id);
    let fresh = phone.tokens.load().unwrap().unwrap();
    assert_ne!(fresh.refresh_token, t.refresh_token);

    let user = http.identity().unwrap().unwrap().user_id;
    let role =
        http.call::<(), Value>(reqwest::Method::GET, "/auth/me", &[], None).await.unwrap()["user"]["role_id"]
            .clone();
    erp.send(
        reqwest::Method::PUT,
        &format!("/users/{user}"),
        json!({"full_name": "U", "role_id": role, "is_active": false}),
    )
    .await;
    let v = phone.store.create_visit(visit(c, None)).unwrap();
    assert_eq!(engine.sync_now().await.unwrap_err(), Error::Sync(TransportError::Unauthorized));
    assert_eq!(engine.status().unwrap().state, SyncState::Unauthorized);
    erp.send(
        reqwest::Method::PUT,
        &format!("/users/{user}"),
        json!({"full_name": "U", "role_id": role, "is_active": true}),
    )
    .await;
    http.login(&email, PASSWORD).await.unwrap();
    engine.sync_now().await.unwrap();
    phone.applied(v.id);
}

/// The registration changes while a till is offline: what it printed stands, and it learns with its next session.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_till_learns_of_a_changed_gstin(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "18", "100", false).await;
    let dir = tempfile::tempdir().unwrap();
    let email = erp.user("Cashier").await;
    let phone = Phone::new(&erp, dir.path(), &email).await;
    phone.till().await;
    phone.sync().await;
    let rate = || phone.store.quote_pos(None, None, &[item(a, dec!(1))]).unwrap().lines[0].line.gst_rate;
    for (gstin, before, after) in [(Value::Null, dec!(18), dec!(0)), (json!(gstin24()), dec!(0), dec!(18))] {
        erp.send(
            reqwest::Method::PUT,
            "/organization",
            json!({"name": "Shop", "gstin": gstin, "state_code": "24"}),
        )
        .await;
        assert_eq!(rate(), before);
        let bill = phone.sell(None, vec![item(a, dec!(1))], dec!(0));
        let r = phone.sync().await;
        assert_eq!((r.applied, r.rejected), (1, 0));
        phone.applied(bill.id);
        let mut t = phone.tokens.load().unwrap().unwrap();
        t.access_token.push('x');
        phone.tokens.save(&t).unwrap();
        let http =
            Arc::new(HttpTransport::new(&erp.url, phone.tokens.clone(), HttpOptions::default()).unwrap());
        let engine = SyncEngine::new(phone.store.clone(), http, SyncConfig::default()).unwrap();
        engine.sync_now().await.unwrap();
        assert_eq!(rate(), after, "the renewed session brought the new registration");
        let bill = phone.sell(None, vec![item(a, dec!(1))], dec!(0));
        assert_eq!(engine.sync_now().await.unwrap().applied, 1);
        phone.applied(bill.id);
    }
}

/// Every default role that may read products can sync, whatever else it may not see.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn every_role_can_sync(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "12", "100", false).await;
    let c = erp.customer("C", "24", None).await;
    for role in ["Sales Manager", "Medical Representative", "Warehouse", "Accountant", "Cashier"] {
        let dir = tempfile::tempdir().unwrap();
        let phone = Phone::new(&erp, dir.path(), &erp.user(role).await).await;
        phone.sync().await;
        assert_eq!(phone.store.catalog_item(a).unwrap().sku, "A", "{role}");
        assert_eq!(phone.store.customer(c).unwrap().customer.name, "C", "{role}");
        if role == "Cashier" {
            phone.till().await;
            let bill = phone.sell(None, vec![item(a, dec!(1))], Decimal::ZERO);
            phone.sync().await;
            phone.applied(bill.id);
        }
    }
}

/// Open defect QA-09: a permission granted later never brings the records the cursor has already passed.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn newly_granted_records_arrive(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let a = erp.product("A", "12", "100", false).await;
    let c = erp.customer("C", "24", None).await;
    let list = erp
        .post(
            "/price-lists",
            json!({"name": "Counter", "channel": "pos", "prices_include_tax": false, "is_active": true}),
        )
        .await;
    erp.send(
        reqwest::Method::PUT,
        &format!("/price-lists/{}/items", list["id"].as_str().unwrap()),
        json!({"items": [{"variant_id": a, "min_qty": "1", "price": "80"}]}),
    )
    .await;
    erp.product("B", "12", "100", false).await; // allowed, and newer than what the till may not see yet
    let few = ["products.read", "inventory.read", "pos.sell"];
    let role = erp.post("/roles", json!({"name": "New hand", "permissions": few})).await;
    let email = erp.user("New hand").await;
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), &email).await;
    phone.sync().await;
    assert!(phone.store.price_lists().unwrap().is_empty() && phone.store.customer(c).is_err());
    let more = ["products.read", "inventory.read", "pos.sell", "pricing.read", "customers.read"];
    erp.send(
        reqwest::Method::PUT,
        &format!("/roles/{}", role["id"].as_str().unwrap()),
        json!({"name": "New hand", "permissions": more}),
    )
    .await;
    phone.http.login(&email, PASSWORD).await.unwrap();
    for _ in 0..5 {
        phone.sync().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(phone.store.customer(c).is_ok(), "customers never arrive");
    let price = phone.store.quote_pos(None, None, &[item(a, dec!(1))]).unwrap().lines[0].line.unit_price;
    assert_eq!(price, dec!(80), "the till sells at the wrong price");
}

/// Master data changing while devices page through it: each ends up with the server's state.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn pulls_during_changes_miss_nothing(pool: PgPool) {
    let erp = Arc::new(Erp::start(pool).await);
    let mut ids = vec![];
    for n in 0..30 {
        ids.push(erp.product(&format!("P{n}"), "12", "100", false).await);
    }
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    let writers: Vec<_> = (0..4)
        .map(|w| {
            let erp = erp.clone();
            tokio::spawn(async move {
                for n in 0..25 {
                    match n % 3 {
                        0 => drop(erp.product(&format!("W{w}-{n}"), "5", "10", true).await),
                        1 => drop(erp.customer(&format!("W{w}-{n}"), "24", None).await),
                        _ => {
                            let c = erp.customer(&format!("W{w}-{n}"), "24", None).await;
                            erp.post("/payments", json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "5"})).await;
                        }
                    }
                }
            })
        })
        .collect();
    while !writers.iter().all(|w| w.is_finished()) {
        phone.sync().await;
    }
    for w in writers {
        w.await.unwrap();
    }
    phone.sync().await;
    phone.assert_mirrors().await;
    phone.store.catalog_item(ids[0]).unwrap();
}

/// The scheduler of the app: a record made offline goes out by itself.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn the_background_loop_sends_new_records(pool: PgPool) {
    let erp = Erp::start(pool).await;
    let c = erp.customer("C", "24", None).await;
    let dir = tempfile::tempdir().unwrap();
    let phone = Phone::new(&erp, dir.path(), "owner@example.com").await;
    phone.sync().await;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let engine = phone.engine.clone();
    let task = tokio::spawn(async move { engine.run(async { drop(stopped.await) }, Arc::default()).await });
    let v = phone.store.create_visit(visit(c, None)).unwrap();
    let done = async {
        while phone.store.document(v.id).unwrap().status == DocumentStatus::Pending {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), done).await.expect("not sent");
    phone.applied(v.id);
    stop.send(()).unwrap();
    task.await.unwrap();
}

fn gstin24() -> String {
    let all = ('0'..='9').chain('A'..='Z').map(|c| format!("24AAPFU0939F1Z{c}"));
    all.into_iter().find(|g| businessos_domain::identity::is_gstin(g)).unwrap()
}
