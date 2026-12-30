//! The command layer against the real server and PostgreSQL, over a connection that can be cut.
//! Needs DATABASE_URL, like the server's own tests.

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use businessos_domain::identity::is_gstin;
use businessos_field::{
    error::Failure,
    sale::{SaleRequest, TenderEntry, complete_sale, quote_order, quote_sale, scan},
    secrets::Keystore,
    session::{App, Session, waiting_days},
};
use businessos_offline_core::{
    DocumentFilter, DocumentStatus, SyncState,
    contracts::{
        Channel,
        finance::{PaymentDirection, PaymentInput, PaymentMethod},
        sales::{OrderInput, OrderItemInput},
        sync::{DeviceInput, NewCustomer, VisitInput},
    },
};
use businessos_server::{AppState, app, config::Config, db::Db};
use chrono::Utc;
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{net::TcpListener, sync::watch};
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "correct horse battery";

#[derive(Default)]
struct MemoryKeystore(Mutex<HashMap<String, Vec<u8>>>);
impl Keystore for MemoryKeystore {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned().map(Zeroizing::new))
    }
    fn set(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

struct NoKeystore;
impl Keystore for NoKeystore {
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Err("no service".into())
    }
    fn set(&self, _: &str, _: &[u8]) -> Result<(), String> {
        Err("no service".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Err("no service".into())
    }
}

/// The server behind a cable that can be pulled.
struct Server {
    url: String,
    cable: watch::Sender<bool>,
    token: String,
    email: String,
}

impl Server {
    async fn start(pool: &PgPool) -> Self {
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
        let real = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let real_addr = real.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(real, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap()
        });
        let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", front.local_addr().unwrap());
        let (cable, plugged) = watch::channel(true);
        tokio::spawn(async move {
            loop {
                let (mut client, _) = front.accept().await.unwrap();
                let mut plugged = plugged.clone();
                tokio::spawn(async move {
                    if !*plugged.borrow() {
                        return;
                    }
                    let mut server = tokio::net::TcpStream::connect(real_addr).await.unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        _ = plugged.wait_for(|p| !p) => {}
                    }
                });
            }
        });
        let email = "owner@example.com".to_owned();
        let gstin = ('0'..='9').chain('A'..='Z').map(|c| format!("24AAAAV0000A1Z{c}")).find(|g| is_gstin(g));
        let body = json!({"organization_name": "Test Pharma", "state_code": "24", "gstin": gstin,
            "full_name": "Owner", "email": email, "password": PASSWORD});
        let mut s = Self { url, cable, token: String::new(), email };
        s.token = s.post("/auth/register", body).await["access_token"].as_str().unwrap().into();
        s
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let r = reqwest::Client::new()
            .post(format!("{}/api/v1{path}", self.url))
            .bearer_auth(&self.token)
            .header("idempotency-key", Uuid::now_v7().to_string())
            .json(&body)
            .send()
            .await
            .unwrap();
        let (status, text) = (r.status(), r.text().await.unwrap());
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// Returns (variant, distributor).
    async fn seed(&self, pool: &PgPool) -> (Uuid, Uuid) {
        let product = self
            .post(
                "/products",
                json!({"category_id": null, "name": "Ashwagandha", "brand": null, "description": null,
                    "hsn_code": "30049011", "gst_rate": "5", "unit": "pcs", "track_batches": false,
                    "is_active": true, "version": null, "variants": [{"id": null, "sku": "ASH", "barcode": "ASH0001",
                    "name": "", "mrp": "320", "sale_price": "299", "sale_price_includes_tax": true,
                    "purchase_price": "110", "reorder_level": "0", "is_active": true}]}),
            )
            .await;
        let variant: Uuid = product["variants"][0]["id"].as_str().unwrap().parse().unwrap();
        let warehouse: Uuid = sqlx::query_scalar("SELECT id FROM warehouses")
            .fetch_one(&mut *self.tx(pool).await)
            .await
            .unwrap();
        self.post(
            "/stock/adjustments",
            json!({"warehouse_id": warehouse, "reason": "Opening stock", "opening": true,
                "lines": [{"variant_id": variant, "batch": null, "quantity": "2", "unit_cost": "110"}]}),
        )
        .await;
        let customer = self
            .post(
                "/customers",
                json!({"code": null, "name": "Shree Distributors", "customer_type": "distributor", "contact_person": null,
                    "phone": "+91 98250 12345", "email": null, "gstin": null, "drug_license_no": null, "state_code": "27",
                    "billing_address": null, "shipping_address": null, "credit_limit": "50000", "credit_days": 30,
                    "price_list_id": null, "territory_id": null, "status": "approved", "email_opt_in": false,
                    "sms_opt_in": false, "whatsapp_opt_in": false, "version": null}),
            )
            .await;
        (variant, customer["id"].as_str().unwrap().parse().unwrap())
    }

    async fn tx(&self, pool: &PgPool) -> businessos_server::db::Tx {
        let mut any = pool.begin().await.unwrap();
        sqlx::query("SELECT set_config('app.auth_scope', 'on', true)").execute(&mut *any).await.unwrap();
        let org = sqlx::query_scalar("SELECT id FROM organizations").fetch_one(&mut *any).await.unwrap();
        Db::new(pool.clone()).tenant(org).await.unwrap()
    }
}

/// Starts the app as after a launch, on the same disk and key store.
fn launch(dir: &Path, keystore: &Arc<MemoryKeystore>) -> App {
    App::new(dir, keystore.clone(), Arc::new(|_| {}))
}

async fn relaunch(dir: &Path, keystore: &Arc<MemoryKeystore>) -> App {
    let app = launch(dir, keystore);
    app.start().await.unwrap();
    app
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out: {what}");
}

async fn synced(app: &App) {
    let s = app.session().unwrap();
    until("sync", || {
        s.sync();
        let now = s.engine.status().unwrap();
        now.state == SyncState::Idle && now.pending == 0 && now.last_success.is_some()
    })
    .await;
}

fn code(e: Failure) -> String {
    serde_json::to_value(e).unwrap()["code"].as_str().unwrap().into()
}

fn item(variant_id: Uuid, quantity: Decimal) -> OrderItemInput {
    OrderItemInput {
        variant_id,
        quantity,
        unit_price: None,
        price_includes_tax: None,
        discount_percent: dec!(0),
        gst_rate: None,
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn offline_work_arrives_exactly_once_after_a_restart(pool: PgPool) {
    let server = Server::start(&pool).await;
    let (variant, distributor) = server.seed(&pool).await;
    let dir = tempfile::tempdir().unwrap();
    let keystore = Arc::new(MemoryKeystore::default());

    let app = launch(dir.path(), &keystore);
    assert!(app.start().await.unwrap().session.is_none());
    assert_eq!(code(launch(dir.path(), &keystore).start().await.unwrap_err()), "ALREADY_OPEN");
    let state = app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap();
    assert_eq!(state.session.unwrap().me.user.email, server.email);
    synced(&app).await;
    let s = app.session().unwrap();
    let till = DeviceInput { name: "Front counter".into(), warehouse_id: None };
    s.store.assign_device(&s.http.register_device(&till).await.unwrap()).unwrap();

    server.cable.send_replace(false);
    s.sync();
    until("offline", || s.engine.status().unwrap().state == SyncState::Offline).await;

    // Three of two in stock: warned about, not refused.
    assert_eq!(scan(&s.store, "ASH0001").unwrap()[0].item.variant_id, variant);
    let items = vec![item(variant, dec!(3))];
    let tenders = vec![
        TenderEntry { method: PaymentMethod::Upi, amount: Some(dec!(400)), reference: Some("upi 1".into()) },
        TenderEntry { method: PaymentMethod::Cash, amount: Some(dec!(500)), reference: None },
    ];
    let quote = quote_sale(&s.store, None, &items, &tenders).unwrap();
    assert_eq!(quote.short, [variant]);
    let request = |total| SaleRequest {
        id: Uuid::now_v7(),
        customer_id: None,
        items: items.clone(),
        tenders: tenders.clone(),
        expected_total: total,
    };
    assert_eq!(code(complete_sale(&s.store, request(dec!(1))).unwrap_err()), "PRICE_CHANGED");
    let sale = complete_sale(&s.store, request(dec!(897))).unwrap();
    assert_eq!((sale.receipt.change, sale.receipt.balance_due), (dec!(3), dec!(0)));
    assert_eq!(sale.receipt.hsn[0].taxable + sale.receipt.hsn[0].tax, sale.receipt.totals.grand_total);
    let bill_no = sale.receipt.bill_no;

    let order = OrderInput {
        id: Some(Uuid::now_v7()),
        channel: Channel::Mr,
        customer_id: distributor,
        warehouse_id: None,
        notes: None,
        external_ref: None,
        ordered_at: None,
        items: vec![item(variant, dec!(10))],
    };
    assert!(quote_order(&s.store, &order).unwrap().quote.totals.igst_total > dec!(0));
    let order = s.store.create_order(order).unwrap();
    let chemist: NewCustomer = serde_json::from_value(json!({
        "id": Uuid::now_v7(), "name": "New Chemist", "customer_type": "retailer", "state_code": "24", "credit_days": 0,
        "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false,
    }))
    .unwrap();
    let chemist = s.store.create_customer(chemist).unwrap();
    s.store
        .create_visit(VisitInput {
            id: None,
            customer_id: chemist.id,
            visited_at: chrono::Utc::now(),
            latitude: None,
            longitude: None,
            purpose: "Introduction".into(),
            outcome: None,
            notes: None,
            next_visit_date: None,
            order_id: None,
        })
        .unwrap();
    s.store
        .create_payment(PaymentInput {
            id: None,
            direction: PaymentDirection::In,
            party_id: distributor,
            method: PaymentMethod::Cheque,
            amount: dec!(1000),
            reference: Some("000123".into()),
            notes: None,
            paid_at: None,
            allocations: None,
        })
        .unwrap();

    // The process ends and starts again without a connection.
    drop((s, app));
    let app = relaunch(dir.path(), &keystore).await;
    let device = app.start().await.unwrap().session.unwrap().device;
    assert_eq!(device.unwrap().name, "Front counter");
    let s = app.session().unwrap();
    assert_eq!(s.engine.status().unwrap().pending, 5);

    server.cable.send_replace(true);
    synced(&app).await;
    synced(&app).await;
    let docs = s.store.documents(&DocumentFilter::default()).unwrap();
    assert_eq!(docs.len(), 5);
    assert!(docs.iter().all(|d| d.status == DocumentStatus::Applied && !d.total_differs), "{docs:?}");

    let mut tx = server.tx(&pool).await;
    let bills: Vec<(String, Decimal)> =
        sqlx::query_as("SELECT invoice_no, grand_total FROM invoices").fetch_all(&mut *tx).await.unwrap();
    assert_eq!(bills, [(bill_no, dec!(897))]);
    for (sql, expected) in [
        ("SELECT count(*) FROM sync_mutations WHERE status = 'applied'", 5),
        ("SELECT count(*) FROM sales_orders WHERE channel = 'mr'", 1),
        ("SELECT count(*) FROM visits", 1),
        ("SELECT count(*) FROM payments", 3), // two tenders and the cheque
        ("SELECT count(*) FROM parties WHERE name = 'New Chemist'", 1),
        (
            "SELECT count(*) FROM (SELECT 1 FROM journal_lines GROUP BY entry_id HAVING sum(debit) <> sum(credit)) x",
            0,
        ),
    ] {
        let n: i64 = sqlx::query_scalar(sql).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(n, expected, "{sql}");
    }
    let id: Uuid = sqlx::query_scalar("SELECT id FROM sales_orders WHERE channel = 'mr'")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(id, order.id);
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn signing_out_keeps_unsent_records_for_the_next_sign_in(pool: PgPool) {
    let server = Server::start(&pool).await;
    let (variant, distributor) = server.seed(&pool).await;
    let dir = tempfile::tempdir().unwrap();
    let keystore = Arc::new(MemoryKeystore::default());
    let app = launch(dir.path(), &keystore);
    app.start().await.unwrap();
    assert_eq!(
        code(app.sign_in("http://erp.example.com", &server.email, PASSWORD).await.unwrap_err()),
        "INVALID"
    );
    let wrong = app.sign_in(&server.url, &server.email, "wrong password").await.unwrap_err();
    assert_eq!(code(wrong), "SYNC");
    app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap();
    synced(&app).await;

    server.cable.send_replace(false);
    let s = app.session().unwrap();
    let order = || -> OrderInput {
        serde_json::from_value(json!({
            "channel": "mr", "customer_id": distributor, "items": [{"variant_id": variant, "quantity": "1"}]
        }))
        .unwrap()
    };
    s.store.create_order(order()).unwrap();
    drop(s);
    assert!(app.sign_out().await.unwrap().session.is_none());
    let names: Vec<String> = keystore.0.lock().unwrap().keys().cloned().collect();
    assert!(names.iter().all(|n| n.starts_with("key ")), "the session must be gone: {names:?}");
    assert_eq!(code(app.store().unwrap_err()), "SIGNED_OUT");

    server.cable.send_replace(true);
    app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap();
    synced(&app).await;
    let orders = async || -> i64 {
        let mut tx = server.tx(&pool).await;
        sqlx::query_scalar("SELECT count(*) FROM sales_orders").fetch_one(&mut *tx).await.unwrap()
    };
    assert_eq!(orders().await, 1);

    // The session has ended on the server: work goes on, and signing in again brings sync back.
    drop(app);
    for (name, secret) in keystore.0.lock().unwrap().iter_mut().filter(|(n, _)| n.starts_with("session ")) {
        let mut tokens: Value = serde_json::from_slice(secret).unwrap();
        (tokens["access_token"], tokens["refresh_token"]) = (json!("stale"), json!(name));
        *secret = tokens.to_string().into_bytes();
    }
    let app = relaunch(dir.path(), &keystore).await;
    let s = app.session().unwrap();
    until("session ended", || s.engine.status().unwrap().state == SyncState::Unauthorized).await;
    s.store.create_order(order()).unwrap();
    let waited = |s: &Session| {
        waiting_days(&s.store, &s.engine.status().unwrap(), Utc::now() + chrono::Duration::days(8)).unwrap()
    };
    assert_eq!(waited(&s), Some(8));
    app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap();
    assert_eq!(app.session().unwrap().store.documents(&DocumentFilter::default()).unwrap().len(), 2);
    synced(&app).await;
    assert_eq!(waited(&app.session().unwrap()), None);
    assert_eq!(orders().await, 2);
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn without_a_key_store_or_key_nothing_is_saved(pool: PgPool) {
    let server = Server::start(&pool).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path(), Arc::new(NoKeystore), Arc::new(|_| {}));
    app.start().await.unwrap();
    let e = app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap_err();
    assert_eq!(code(e), "KEYSTORE_UNAVAILABLE");
    drop(app);
    let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(files, ["app.lock"]);

    let keystore = Arc::new(MemoryKeystore::default());
    let app = launch(dir.path(), &keystore);
    app.start().await.unwrap();
    app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap();
    app.sign_out().await.unwrap();
    keystore.0.lock().unwrap().clear();
    let e = app.sign_in(&server.url, &server.email, PASSWORD).await.unwrap_err();
    assert_eq!(code(e), "KEY_MISSING");
    assert!(!keystore.0.lock().unwrap().keys().any(|k| k.starts_with("key ")), "no replacement key is made");
}
