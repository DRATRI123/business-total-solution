//! Second review of the QA fixes: the pull cursor (QA-09), with the real client against the real server.
use std::{net::SocketAddr, path::Path, sync::Arc};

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
    async fn stock(&self, pool: &PgPool) {
        let mut tx = Db::new(pool.clone())
            .tenant(self.owner.identity().unwrap().unwrap().organization_id)
            .await
            .unwrap();
        sqlx::query("INSERT INTO stock_balances (id, organization_id, warehouse_id, variant_id, on_hand, reserved, avg_cost)
                     SELECT gen_random_uuid(), organization_id, id, $1, 7, 0, 1 FROM warehouses")
            .bind(self.product)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

fn id(v: &Value) -> Uuid {
    v.as_str().unwrap_or_else(|| panic!("no id: {v}")).parse().unwrap()
}

/// The transport of a phone, optionally as if talking to the server from before the fix.
struct Phone {
    http: HttpTransport,
    before_the_fix: bool,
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
        let mut page = self.http.pull(cursor, limit).await?;
        if self.before_the_fix {
            page.cursor = page.cursor.rsplit_once(':').unwrap().0.into();
        }
        Ok(page)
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

async fn phone(erp: &Erp, dir: &Path, before_the_fix: bool, page_size: u32) -> (Arc<Store>, SyncEngine) {
    let http = transport(&erp.url);
    let me = http.login(EMAIL, PASSWORD).await.unwrap();
    let store =
        Arc::new(Store::open(dir, http.identity().unwrap().unwrap(), &StoreKey::new([7; 32])).unwrap());
    store.save_profile(&me).unwrap();
    let config = SyncConfig { page_size, ..Default::default() };
    let engine = SyncEngine::new(store.clone(), Arc::new(Phone { http, before_the_fix }), config).unwrap();
    (store, engine)
}

const ALL: [&str; 5] = ["products.read", "pricing.read", "customers.read", "inventory.read", "pos.sell"];

/// Taking a permission away, swapping one for another and giving it back: the phone holds what the role may read.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn records_follow_the_permissions(pool: PgPool) {
    let erp = Erp::start(pool, &ALL).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine) = phone(&erp, dir.path(), false, 1).await;
    let mut first = true;
    for held in [
        &ALL[..],
        &["products.read", "pricing.read", "inventory.read"],
        &["products.read", "customers.read", "inventory.read"],
        &["products.read"],
        &ALL[..],
    ] {
        erp.permit(held).await;
        let mut resets = 0;
        // Changes show up once no older transaction is open in the whole database cluster.
        for _ in 0..50 {
            resets += engine.sync_now().await.unwrap().reset as u32;
            if store.warehouses().unwrap().is_empty() != held.contains(&"inventory.read") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(resets, !first as u32, "{held:?}");
        first = false;
        assert!(store.catalog_item(erp.product).is_ok(), "{held:?}");
        assert_eq!(store.customer(erp.customer).is_ok(), held.contains(&"customers.read"), "{held:?}");
        assert_eq!(!store.price_lists().unwrap().is_empty(), held.contains(&"pricing.read"), "{held:?}");
        assert_eq!(!store.warehouses().unwrap().is_empty(), held.contains(&"inventory.read"), "{held:?}");
    }
}

/// Permissions changing during a long pull cost at most one reset per run and settle afterwards.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn changes_while_paging_settle(pool: PgPool) {
    let erp = Arc::new(Erp::start(pool, &ALL).await);
    let dir = tempfile::tempdir().unwrap();
    let (store, engine) = phone(&erp, dir.path(), false, 1).await;
    let admin = {
        let erp = erp.clone();
        tokio::spawn(async move {
            for n in 0..40 {
                erp.permit(if n % 2 == 0 { &ALL[..1] } else { &ALL[..] }).await;
            }
        })
    };
    let (mut ok, mut failed) = (0, 0);
    while !admin.is_finished() {
        match engine.sync_now().await {
            Ok(_) => ok += 1,
            Err(_) => failed += 1,
        }
    }
    admin.await.unwrap();
    println!("while changing: {ok} complete, {failed} interrupted");
    for _ in 0..50 {
        engine.sync_now().await.unwrap();
        if store.customer(erp.customer).is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the customer never arrives");
}

/// Open defect: a phone that synced before the upgrade holds a cursor of three parts. The server calls it malformed
/// (422) instead of asking for a new start, so the phone never gets master data or stock again.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn phones_from_before_the_upgrade_keep_syncing(pool: PgPool) {
    let erp = Erp::start(pool, &ALL).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine) = phone(&erp, dir.path(), true, 500).await;
    engine.sync_now().await.unwrap();
    store.close();
    drop(engine);
    let (_store, engine) = phone(&erp, dir.path(), false, 500).await;
    for n in 0..3 {
        if let Err(e) = engine.sync_now().await {
            println!("sync {n}: {e:?}");
        }
    }
    engine.sync_now().await.expect("still not syncing");
}

/// Open defect: stock is not part of the pull, so a phone whose role lost `inventory.read` keeps the levels it had.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stock_goes_away_with_its_permission(pool: PgPool) {
    let erp = Erp::start(pool.clone(), &ALL).await;
    erp.stock(&pool).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine) = phone(&erp, dir.path(), false, 500).await;
    let mut warehouse = None;
    for _ in 0..50 {
        engine.sync_now().await.unwrap();
        warehouse = store.warehouses().unwrap().first().map(|w| w.id);
        if warehouse.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let warehouse = warehouse.expect("no warehouse");
    assert_eq!(store.available_stock(warehouse, erp.product).unwrap(), 7.into());
    erp.permit(&["products.read", "customers.read"]).await;
    assert!(engine.sync_now().await.unwrap().reset);
    assert!(store.warehouses().unwrap().is_empty());
    assert_eq!(store.available_stock(warehouse, erp.product).unwrap(), 0.into());
}

/// Open defect: without `products.read` every pull is refused (403), so nothing is ever removed and customers with
/// their balances stay readable on the phone.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_role_without_products_loses_the_rest_too(pool: PgPool) {
    let erp = Erp::start(pool, &ALL).await;
    let dir = tempfile::tempdir().unwrap();
    let (store, engine) = phone(&erp, dir.path(), false, 500).await;
    for _ in 0..50 {
        engine.sync_now().await.unwrap();
        if store.customer(erp.customer).is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(store.customer(erp.customer).is_ok());
    erp.permit(&["pos.sell"]).await;
    for _ in 0..3 {
        println!("{:?}", engine.sync_now().await);
    }
    assert!(store.customer(erp.customer).is_err(), "the customer is still on the phone");
}
