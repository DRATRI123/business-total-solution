//! Independent review: resyncs that are cut short, and local work under a role that changes.
use std::{
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::SeqCst},
    },
    time::Duration,
};

use async_trait::async_trait;
use businessos_offline_core::{
    contracts::{auth::Me, sync::*},
    *,
};
use businessos_server::{AppState, app, config::Config, db::Db};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const EMAIL: &str = "hand@example.com";

struct Erp {
    url: String,
    owner: HttpTransport,
    role: String,
    product: Uuid,
    customer: Uuid,
    list: String,
}

fn transport(url: &str) -> HttpTransport {
    HttpTransport::new(url, Arc::new(MemoryTokenStore::default()), HttpOptions::default()).unwrap()
}

impl Erp {
    /// One product with a price list, one customer with stock, and a user whose role holds `permissions`.
    async fn start(pool: PgPool, permissions: &[&str]) -> Self {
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
        let router = app(AppState::new(Db::new(pool), config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        let body = json!({"organization_name": "Shop", "state_code": "24", "full_name": "Owner",
            "email": "owner@example.com", "password": PASSWORD});
        let res = reqwest::Client::new()
            .post(format!("{url}/api/v1/auth/register"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 201);
        let owner = transport(&url);
        owner.login("owner@example.com", PASSWORD).await.unwrap();
        let mut erp = Self {
            url,
            owner,
            role: String::new(),
            product: Uuid::nil(),
            customer: Uuid::nil(),
            list: String::new(),
        };
        let p = erp
            .send(Method::POST, "/products", json!({"name": "A", "gst_rate": "12", "unit": "pcs", "track_batches": false,
                "is_active": true, "variants": [{"sku": "A", "name": "", "sale_price": "100", "sale_price_includes_tax": false,
                "purchase_price": "1", "reorder_level": "0", "is_active": true}]}))
            .await;
        erp.product = id(&p["variants"][0]["id"]);
        let c = erp
            .send(Method::POST, "/customers", json!({"code": "C", "name": "C", "customer_type": "retailer", "state_code": "24",
                "credit_days": 0, "status": "approved", "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}))
            .await;
        erp.customer = id(&c["id"]);
        let l = json!({"name": "Counter", "channel": "pos", "prices_include_tax": false, "is_active": true});
        erp.list = erp.send(Method::POST, "/price-lists", l).await["id"].as_str().unwrap().into();
        let items = json!({"items": [{"variant_id": erp.product, "min_qty": "1", "price": "80"}]});
        erp.send(Method::PUT, &format!("/price-lists/{}/items", erp.list), items).await;
        let role =
            erp.send(Method::POST, "/roles", json!({"name": "Hand", "permissions": permissions})).await;
        erp.role = role["id"].as_str().unwrap().into();
        let user = json!({"email": EMAIL, "full_name": "Hand", "password": PASSWORD, "role_id": erp.role});
        erp.send(Method::POST, "/users", user).await;
        erp
    }
    async fn send(&self, method: Method, path: &str, body: Value) -> Value {
        self.owner.call(method, path, &[], Some(&body)).await.unwrap_or_else(|e| panic!("{path}: {e:?}"))
    }
    async fn permit(&self, permissions: &[&str]) {
        let body = json!({"name": "Hand", "permissions": permissions});
        self.send(Method::PUT, &format!("/roles/{}", self.role), body).await;
    }
}

fn id(v: &Value) -> Uuid {
    v.as_str().unwrap_or_else(|| panic!("no id: {v}")).parse().unwrap()
}

/// The transport of a phone whose connection can break during a pull.
struct Phone {
    http: HttpTransport,
    /// Pulls that still succeed before the connection is lost; negative for no limit.
    pulls: Arc<AtomicI64>,
}
#[async_trait]
impl Transport for Phone {
    fn identity(&self) -> Result<Option<Identity>, TransportError> {
        self.http.identity()
    }
    async fn push(&self, r: &PushRequest) -> Result<PushResponse, TransportError> {
        self.http.push(r).await
    }
    async fn pull(&self, cursor: Option<&str>, limit: u32) -> Result<PullResponse, TransportError> {
        // One sync runs at a time, so nobody else counts here.
        let left = self.pulls.load(SeqCst);
        self.pulls.store(if left > 0 { left - 1 } else { left }, SeqCst);
        if left == 0 {
            return Err(TransportError::Offline { message: "test".into() });
        }
        self.http.pull(cursor, limit).await
    }
    async fn stock(&self, w: Option<Uuid>) -> Result<Vec<StockLevel>, TransportError> {
        self.http.stock(w).await
    }
    async fn devices(&self) -> Result<Vec<Device>, TransportError> {
        self.http.devices().await
    }
    async fn refresh(&self) -> Result<Option<Me>, TransportError> {
        self.http.refresh().await
    }
}

async fn phone(erp: &Erp, dir: &Path) -> (Arc<Store>, SyncEngine, Arc<AtomicI64>) {
    let http = transport(&erp.url);
    let me = http.login(EMAIL, PASSWORD).await.unwrap();
    let store =
        Arc::new(Store::open(dir, http.identity().unwrap().unwrap(), &StoreKey::new([7; 32])).unwrap());
    store.save_profile(&me).unwrap();
    let pulls = Arc::new(AtomicI64::new(-1));
    let config = SyncConfig { page_size: 1, ..Default::default() };
    let engine =
        SyncEngine::new(store.clone(), Arc::new(Phone { http, pulls: pulls.clone() }), config).unwrap();
    (store, engine, pulls)
}

const ALL: [&str; 6] =
    ["products.read", "pricing.read", "customers.read", "customers.write", "inventory.read", "orders.create"];

async fn filled(erp: &Erp, store: &Store, engine: &SyncEngine) {
    for _ in 0..100 {
        engine.sync_now().await.unwrap();
        if store.customer(erp.customer).is_ok() && !store.warehouses().unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the phone stays empty");
}

/// The connection breaks after every possible page of the resync that follows a lost permission, and the role changes
/// back and forth meanwhile. In the end the phone holds what the role may read, nothing more and nothing less.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_resync_cut_short_still_drops_records(pool: PgPool) {
    let erp = Erp::start(pool, &ALL).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine, pulls) = phone(&erp, dir.path()).await;
    filled(&erp, &store, &engine).await;
    for cut in 0..6 {
        erp.permit(&["products.read"]).await;
        pulls.store(cut, SeqCst);
        let first = engine.sync_now().await;
        if cut % 2 == 1 {
            // Given back for a moment and taken away again, with another break.
            erp.permit(&ALL).await;
            pulls.store(cut, SeqCst);
            let _ = engine.sync_now().await;
            erp.permit(&["products.read"]).await;
        }
        pulls.store(-1, SeqCst);
        engine.sync_now().await.unwrap();
        println!("cut {cut}: {:?}", first.map(|r| r.pulled));
        assert!(store.catalog_item(erp.product).is_ok(), "cut {cut}");
        assert!(store.customer(erp.customer).is_err(), "cut {cut}: the customer is still there");
        assert!(
            store.price_lists().unwrap().is_empty() && store.warehouses().unwrap().is_empty(),
            "cut {cut}"
        );
        erp.permit(&ALL).await;
        filled(&erp, &store, &engine).await;
        assert!(!store.price_lists().unwrap().is_empty(), "cut {cut}");
    }
}

/// Work done offline survives a loss of permissions: the server's verdict is shown and nothing disappears.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn local_work_survives_a_lost_permission(pool: PgPool) {
    let erp = Erp::start(pool, &ALL).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine, _) = phone(&erp, dir.path()).await;
    filled(&erp, &store, &engine).await;
    let new = store
        .create_customer(
            serde_json::from_value(
                json!({"id": Uuid::now_v7(), "name": "Dr Rao", "customer_type": "doctor", "state_code": "24",
                "credit_days": 0, "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}),
            )
            .unwrap(),
        )
        .unwrap();
    let order = store
        .create_order(
            serde_json::from_value(json!({"channel": "mr", "customer_id": new.id,
                "items": [{"variant_id": erp.product, "quantity": "2"}]}))
            .unwrap(),
        )
        .unwrap();
    erp.permit(&["products.read"]).await;
    let r = engine.sync_now().await.unwrap();
    assert_eq!((r.applied, r.rejected, r.reset), (0, 2, true), "{r:?}");
    let left = store.documents(&DocumentFilter::default()).unwrap();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(store.customer(new.id).is_ok(), "the refused customer disappeared");
    assert!(store.customer(erp.customer).is_err());
    for d in [new.id, order.id] {
        assert!(left.iter().any(|l| l.id == d));
    }
}
