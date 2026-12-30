//! QA: every operation of the generated OpenAPI document, driven as every default role, without a
//! session and with another tenant's ids. A route added without a line in `RULES` fails the suite.
mod common;

use std::collections::BTreeMap;

use businessos_contracts::permissions::{DEFAULT_ROLES, grants};
use common::{PASSWORD, TestApp};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Permission per operation as printed in docs/contracts/README.md; `a|b` means either.
const RULES: &[(&str, &str, &str)] = &[
    ("GET", "/organization", ""),
    ("PUT", "/organization", "org.manage"),
    ("GET", "/users", "users.read"),
    ("POST", "/users", "users.manage"),
    ("PUT", "/users/{id}", "users.manage"),
    ("GET", "/roles", "users.read"),
    ("POST", "/roles", "users.manage"),
    ("PUT", "/roles/{id}", "users.manage"),
    ("GET", "/territories", ""),
    ("POST", "/territories", "users.manage"),
    ("GET", "/audit-log", "audit.read"),
    ("GET", "/categories", "products.read"),
    ("POST", "/categories", "products.write"),
    ("PUT", "/categories/{id}", "products.write"),
    ("GET", "/products", "products.read"),
    ("GET", "/products/{id}", "products.read"),
    ("POST", "/products", "products.write"),
    ("PUT", "/products/{id}", "products.write"),
    ("GET", "/catalog", "products.read"),
    ("GET", "/price-lists", "pricing.read"),
    ("POST", "/price-lists", "pricing.write"),
    ("PUT", "/price-lists/{id}", "pricing.write"),
    ("GET", "/price-lists/{id}/items", "pricing.read"),
    ("PUT", "/price-lists/{id}/items", "pricing.write"),
    ("GET", "/customers", "customers.read"),
    ("GET", "/customers/{id}", "customers.read"),
    ("POST", "/customers", "customers.write"),
    ("PUT", "/customers/{id}", "customers.write"),
    ("GET", "/customers/{id}/ledger", "payments.read"),
    ("GET", "/suppliers", "suppliers.read"),
    ("GET", "/suppliers/{id}", "suppliers.read"),
    ("POST", "/suppliers", "suppliers.write"),
    ("PUT", "/suppliers/{id}", "suppliers.write"),
    ("GET", "/suppliers/{id}/ledger", "payments.read"),
    ("GET", "/warehouses", "inventory.read"),
    ("POST", "/warehouses", "inventory.write"),
    ("PUT", "/warehouses/{id}", "inventory.write"),
    ("GET", "/stock", "inventory.read"),
    ("GET", "/stock/movements", "inventory.read"),
    ("POST", "/stock/adjustments", "inventory.write"),
    ("POST", "/stock/transfers", "inventory.write"),
    ("GET", "/purchase-orders", "purchases.read"),
    ("GET", "/purchase-orders/{id}", "purchases.read"),
    ("POST", "/purchase-orders", "purchases.write"),
    ("POST", "/purchase-orders/{id}/cancel", "purchases.write"),
    ("GET", "/goods-receipts", "purchases.read"),
    ("POST", "/goods-receipts", "purchases.write"),
    ("POST", "/orders/quote", "orders.create|pos.sell"),
    ("GET", "/orders", "orders.read"),
    ("GET", "/orders/{id}", "orders.read"),
    ("POST", "/orders", "orders.create"),
    ("POST", "/orders/{id}/approve", "orders.approve"),
    ("POST", "/orders/{id}/cancel", "orders.approve"),
    ("POST", "/orders/{id}/invoice", "invoices.create"),
    ("POST", "/orders/{id}/dispatch", "orders.fulfil"),
    ("POST", "/orders/{id}/deliver", "orders.fulfil"),
    ("GET", "/invoices", "invoices.read|pos.sell"),
    ("GET", "/invoices/{id}", "invoices.read|pos.sell"),
    ("POST", "/invoices/{id}/returns", "returns.create"),
    ("GET", "/credit-notes", "invoices.read"),
    ("POST", "/pos/sales", "pos.sell"),
    ("GET", "/payments", "payments.read"),
    ("POST", "/payments", "payments.create"),
    ("GET", "/customers/{id}/advance", "payments.read"),
    ("POST", "/customers/{id}/apply-advance", "payments.create"),
    ("GET", "/accounting/trial-balance", "accounting.read"),
    ("GET", "/accounting/closed-period", "accounting.read"),
    ("PUT", "/accounting/closed-period", "accounting.close"),
    ("GET", "/reports/dashboard", "reports.read"),
    ("GET", "/reports/gst-summary", "reports.read"),
    ("GET", "/reports/receivables-aging", "reports.read"),
    ("GET", "/visits", "visits.create|visits.read_all"),
    ("POST", "/visits", "visits.create"),
    ("GET", "/sync/devices", "pos.sell"),
    ("POST", "/sync/devices", "pos.sell"),
    ("PUT", "/sync/devices/{id}", "sync.manage"),
    // Any session may push; the permission is checked per mutation.
    ("POST", "/sync/push", ""),
    ("GET", "/sync/pull", ""),
    ("GET", "/sync/stock", "inventory.read"),
    ("GET", "/sync/rejected", "sync.manage"),
    ("POST", "/sync/rejected/{mutation_id}/resolve", "sync.manage"),
    ("GET", "/auth/me", ""),
];
const PUBLIC: &[&str] = &["/auth/register", "/auth/login", "/auth/refresh", "/auth/logout"];

/// One organization with at least one record behind every route.
struct World {
    app: TestApp,
    mark: String,
    ids: BTreeMap<&'static str, String>,
}

impl World {
    async fn new(app: TestApp, mark: &str) -> Self {
        let mut w = Self { app, mark: mark.into(), ids: BTreeMap::new() };
        let main = w.app.get("/warehouses").await[0]["id"].clone();
        w.put("warehouse", &main);
        w.make("territory", "/territories").await;
        w.make("category", "/categories").await;
        w.make("role", "/roles").await;
        w.make("user", "/users").await;
        w.make("price_list", "/price-lists").await;
        w.make("customer", "/customers").await;
        w.make("supplier", "/suppliers").await;
        w.make("warehouse2", "/warehouses").await;
        let p = w.app.post("/products", w.body("POST", "/products").unwrap()).await;
        w.put("product", &p["id"]);
        w.put("variant", &p["variants"][0]["id"]);
        let items = format!("/price-lists/{}/items", w.id("price_list"));
        w.app.put(&items, w.body("PUT", "/price-lists/{id}/items").unwrap()).await;
        w.app.post("/stock/adjustments", w.body("POST", "/stock/adjustments").unwrap()).await;
        let po = w.app.post("/purchase-orders", w.body("POST", "/purchase-orders").unwrap()).await;
        w.put("purchase_order", &po["id"]);
        w.put("purchase_order_item", &po["items"][0]["id"]);
        w.make("goods_receipt", "/goods-receipts").await;
        w.make("order", "/orders").await;
        w.app.post(&format!("/orders/{}/approve", w.id("order")), json!({})).await;
        let inv = w.app.post(&format!("/orders/{}/invoice", w.id("order")), json!({})).await;
        w.put("invoice", &inv["id"]);
        w.put("invoice_item", &inv["items"][0]["id"]);
        w.make("payment", "/payments").await;
        w.make("visit", "/visits").await;
        w.make("device", "/sync/devices").await;
        let bad = Uuid::now_v7();
        w.app
            .post(
                "/sync/push",
                json!({"device_id": null, "mutations": [{"id": bad, "kind": "visit.create",
            "payload": {"id": Uuid::now_v7(), "customer_id": Uuid::now_v7(), "visited_at": "2026-04-02T00:00:00Z", "purpose": w.mark},
            "created_at": "2026-04-02T00:00:00Z"}]}),
            )
            .await;
        w.put("mutation", &json!(bad));
        w
    }
    fn put(&mut self, k: &'static str, v: &Value) {
        self.ids.insert(k, v.as_str().unwrap_or_else(|| panic!("{k}: {v}")).into());
    }
    fn id(&self, k: &str) -> &str {
        &self.ids[k]
    }
    async fn make(&mut self, k: &'static str, path: &str) {
        let v = self.app.post(path, self.body("POST", path).unwrap()).await;
        self.put(k, &v["id"]);
    }

    /// The path with this world's own record in it.
    fn path(&self, template: &str) -> String {
        let owner = match template.split('/').nth(1).unwrap() {
            "users" => "user",
            "roles" => "role",
            "categories" => "category",
            "products" => "product",
            "price-lists" => "price_list",
            "customers" => "customer",
            "suppliers" => "supplier",
            "warehouses" => "warehouse2",
            "purchase-orders" => "purchase_order",
            "orders" => "order",
            "invoices" => "invoice",
            _ if template.contains("mutation_id") => "mutation",
            _ => "device",
        };
        template.replace("{id}", self.id(owner)).replace("{mutation_id}", self.id("mutation"))
    }

    /// A body the server would accept from this organization's owner.
    fn body(&self, method: &str, path: &str) -> Option<Value> {
        let (i, m) = (|k: &str| self.id(k), &self.mark);
        let new = Uuid::now_v7().simple().to_string();
        let short = &new[24..];
        Some(match (method, path) {
            ("GET", _) => return None,
            (_, "/organization") => json!({"name": format!("{m} org"), "state_code": "24"}),
            (_, "/accounting/closed-period") => json!({"closed_until": null}),
            (_, "/users") => json!({"email": format!("{new}@example.com"), "full_name": format!("{m} user"),
                "password": PASSWORD, "role_id": i("role"), "territory_id": i("territory")}),
            (_, "/users/{id}") => json!({"full_name": format!("{m} user"), "role_id": i("role"),
                "territory_id": i("territory"), "is_active": true}),
            (_, "/roles" | "/roles/{id}") => {
                json!({"name": format!("{m} {short}"), "permissions": ["products.read"]})
            }
            (_, "/territories") => {
                json!({"name": format!("{m} {short}"), "parent_id": self.ids.get("territory")})
            }
            (_, "/categories") => {
                json!({"name": format!("{m} {short}"), "parent_id": self.ids.get("category")})
            }
            (_, "/categories/{id}") => json!({"name": format!("{m} {short}")}),
            (_, "/products" | "/products/{id}") => {
                json!({"category_id": i("category"), "name": format!("{m} {short}"),
                "hsn_code": "3004", "gst_rate": "12", "unit": "pcs", "track_batches": false, "is_active": true, "version": 1,
                "variants": [{"id": if path.ends_with('}') { json!(i("variant")) } else { Value::Null }, "sku": short, "name": m,
                    "sale_price": "100", "sale_price_includes_tax": false, "purchase_price": "77.77", "reorder_level": "0", "is_active": true}]})
            }
            (_, "/price-lists" | "/price-lists/{id}") => {
                json!({"name": format!("{m} {short}"), "prices_include_tax": false, "is_active": true})
            }
            (_, "/price-lists/{id}/items") => {
                json!({"items": [{"variant_id": i("variant"), "min_qty": "1", "price": "95"}]})
            }
            (_, "/customers" | "/customers/{id}") => {
                json!({"code": format!("{m}-{short}"), "name": format!("{m} customer"),
                "customer_type": "retailer", "state_code": "24", "credit_limit": null, "credit_days": 0, "status": "approved",
                "price_list_id": i("price_list"), "territory_id": i("territory"), "email_opt_in": false, "sms_opt_in": false,
                "whatsapp_opt_in": false, "version": 1})
            }
            (_, "/suppliers" | "/suppliers/{id}") => {
                json!({"code": format!("{m}-S{short}"), "name": format!("{m} supplier"),
                "state_code": "24", "credit_days": 0, "version": 1})
            }
            (_, "/warehouses" | "/warehouses/{id}") => {
                json!({"code": short[..6].to_uppercase(), "name": format!("{m} godown"),
                "state_code": "24", "is_default": false, "is_active": true})
            }
            (_, "/stock/adjustments") => json!({"warehouse_id": i("warehouse"), "opening": true, "reason": m,
                "lines": [{"variant_id": i("variant"), "quantity": "100", "unit_cost": "77.77"}]}),
            (_, "/stock/transfers") => {
                json!({"from_warehouse_id": i("warehouse"), "to_warehouse_id": i("warehouse2"),
                "lines": [{"variant_id": i("variant"), "quantity": "1"}]})
            }
            (_, "/purchase-orders") => json!({"supplier_id": i("supplier"), "warehouse_id": i("warehouse"),
                "items": [{"variant_id": i("variant"), "quantity": "5", "unit_cost": "77.77"}]}),
            (_, "/goods-receipts") => {
                json!({"purchase_order_id": i("purchase_order"), "supplier_id": i("supplier"),
                "warehouse_id": i("warehouse"), "supplier_invoice_no": short, "supplier_invoice_date": "2026-04-02",
                "items": [{"purchase_order_item_id": i("purchase_order_item"), "variant_id": i("variant"), "quantity": "1", "unit_cost": "77.77"}]})
            }
            (_, "/orders" | "/orders/quote") => json!({"channel": "wholesale", "customer_id": i("customer"),
                "warehouse_id": i("warehouse"), "items": [{"variant_id": i("variant"), "quantity": "2"}]}),
            (_, "/orders/{id}/cancel") => json!({"reason": m}),
            (_, "/orders/{id}/dispatch") => json!({"carrier": m}),
            (_, "/invoices/{id}/returns") => json!({"reason": m,
                "items": [{"invoice_item_id": i("invoice_item"), "quantity": "1", "restock": true}]}),
            (_, "/pos/sales") => {
                json!({"id": Uuid::now_v7(), "warehouse_id": i("warehouse"), "customer_id": i("customer"),
                "items": [{"variant_id": i("variant"), "quantity": "1"}], "tenders": [{"method": "cash", "amount": "50"}]})
            }
            (_, "/payments") => {
                json!({"id": Uuid::now_v7(), "direction": "in", "party_id": i("customer"), "method": "cash",
                "amount": "10", "allocations": [{"invoice_id": i("invoice"), "amount": "5"}]})
            }
            (_, "/customers/{id}/apply-advance") => {
                json!({"allocations": [{"invoice_id": i("invoice"), "amount": "1"}]})
            }
            (_, "/visits") => {
                json!({"id": Uuid::now_v7(), "customer_id": i("customer"), "order_id": i("order"),
                "visited_at": "2026-04-02T00:00:00Z", "purpose": m})
            }
            (_, "/sync/devices") => json!({"name": format!("{m} till"), "warehouse_id": i("warehouse")}),
            (_, "/sync/devices/{id}") => {
                json!({"name": format!("{m} till"), "warehouse_id": i("warehouse"), "is_active": true})
            }
            (_, "/sync/push") => json!({"device_id": null, "mutations": []}),
            (_, "/sync/rejected/{mutation_id}/resolve") => json!({"note": m}),
            _ => json!({}),
        })
    }

    /// Row counts and newest change of everything the organization owns.
    async fn fingerprint(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for t in [
            "organizations",
            "users",
            "roles",
            "territories",
            "audit_log",
            "categories",
            "products",
            "product_variants",
            "price_lists",
            "price_list_items",
            "parties",
            "warehouses",
            "batches",
            "stock_balances",
            "stock_movements",
            "stock_reservations",
            "purchase_orders",
            "goods_receipts",
            "sales_orders",
            "sales_order_items",
            "invoices",
            "invoice_items",
            "credit_notes",
            "payments",
            "payment_allocations",
            "advance_uses",
            "visits",
            "devices",
            "sync_mutations",
            "journal_entries",
            "journal_lines",
        ] {
            let mut tx =
                businessos_server::db::Db::new(self.app.pool.clone()).tenant(self.app.org).await.unwrap();
            let sql =
                format!("SELECT md5(coalesce(string_agg(t::text, '|' ORDER BY t::text), '')) FROM {t} t");
            let v: String = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(&mut *tx).await.unwrap();
            out.push((t.into(), v));
        }
        out
    }
}

async fn two_worlds(pool: PgPool) -> (World, World) {
    let a = TestApp::new(pool).await;
    let b = TestApp::register(a.router.clone(), a.pool.clone(), "other@example.com").await;
    (World::new(a, "ALPHAORG").await, World::new(b, "BETAORG").await)
}

fn allowed(permissions: &[String], rule: &str) -> bool {
    rule.is_empty() || rule.split('|').any(|p| grants(permissions, p))
}

#[test]
fn every_documented_operation_has_a_rule() {
    let doc = serde_json::to_value(businessos_server::openapi()).unwrap();
    let mut missing = vec![];
    let mut seen = 0;
    for (path, ops) in doc["paths"].as_object().unwrap() {
        let short = path.strip_prefix("/api/v1").unwrap_or(path);
        for method in ops.as_object().unwrap().keys().map(|m| m.to_uppercase()) {
            if !["GET", "POST", "PUT", "DELETE", "PATCH"].contains(&method.as_str()) {
                continue;
            }
            seen += 1;
            if short != "/health"
                && !PUBLIC.contains(&short)
                && !RULES.iter().any(|(m, p, _)| *m == method && *p == short)
            {
                missing.push(format!("{method} {short}"));
            }
        }
    }
    assert!(missing.is_empty(), "no permission rule for {missing:?}");
    assert_eq!(seen, RULES.len() + PUBLIC.len() + 1, "a rule names an operation that does not exist");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn every_operation_refuses_requests_without_a_session(pool: PgPool) {
    let w = World::new(TestApp::new(pool).await, "ALPHAORG").await;
    for token in ["", "x", "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ4In0."] {
        let nobody = TestApp { token: token.into(), ..w.app.clone() };
        for (method, path, _) in RULES {
            let (status, v) = nobody.call(method, &w.path(path), None, w.body(method, path)).await;
            assert_eq!(status, 401, "{method} {path} with {token:?}: {v}");
        }
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn every_operation_obeys_the_permission_table(pool: PgPool) {
    let w = World::new(TestApp::new(pool).await, "ALPHAORG").await;
    let none = w.app.post("/roles", json!({"name": "Nothing", "permissions": []})).await;
    let mut roles: Vec<(String, Vec<String>, TestApp)> = vec![];
    for (role, permissions) in DEFAULT_ROLES {
        let held = permissions.iter().map(|p| p.to_string()).collect();
        roles.push(((*role).into(), held, w.app.as_role(role).await));
    }
    assert!(none["id"].is_string());
    roles.push(("Nothing".into(), vec![], w.app.as_role("Nothing").await));
    let mut wrong = vec![];
    for (role, held, user) in &roles {
        for (method, path, rule) in RULES {
            let (status, v) = user.call(method, &w.path(path), None, w.body(method, path)).await;
            let status = status.as_u16();
            // The creator of a pending order may cancel it, so others get 404 or 403.
            let refused = status == 403 || (*path == "/orders/{id}/cancel" && status == 404);
            if refused == allowed(held, rule) || status == 401 || status >= 500 {
                wrong.push(format!("{role}: {method} {path} -> {status} {v}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    w.app.assert_books_consistent().await;
    w.app.assert_stock_value_booked().await;
}

fn uuids(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::String(s) if Uuid::parse_str(s).is_ok() => out.push(at.into()),
        Value::Object(o) => o.iter().for_each(|(k, v)| uuids(v, &format!("{at}/{k}"), out)),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, v)| uuids(v, &format!("{at}/{i}"), out)),
        _ => {}
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn no_operation_reaches_another_tenant(pool: PgPool) {
    let (a, b) = two_worlds(pool).await;
    let before = a.fingerprint().await;
    let clean = |what: &str, v: &Value| {
        let s = v.to_string();
        assert!(!s.contains("ALPHAORG"), "{what} shows another tenant's data: {s}");
    };
    // The other tenant's id in the path.
    for (method, path, _) in RULES.iter().filter(|r| r.1.contains('{')) {
        let (status, v) = b.app.call(method, &a.path(path), None, b.body(method, path)).await;
        clean(&format!("{method} {path}"), &v);
        assert_eq!(status, 404, "{method} {path}: {v}");
    }
    // The other tenant's id in each place of an otherwise valid body.
    let mut tried = 0;
    for (method, path, _) in RULES.iter().filter(|r| r.0 != "GET") {
        let good = b.body(method, path).unwrap();
        let mut places = vec![];
        uuids(&good, "", &mut places);
        for place in places.iter().filter(|p| *p != "/id") {
            let mut body = b.body(method, path).unwrap();
            let own = body.pointer(place).unwrap().as_str().unwrap().to_owned();
            let Some((kind, _)) = b.ids.iter().find(|(_, v)| **v == own) else { panic!("{path} {place}") };
            *body.pointer_mut(place).unwrap() = json!(a.id(kind));
            let (status, v) = b.app.call(method, &b.path(path), None, Some(body)).await;
            tried += 1;
            clean(&format!("{method} {path} {place}"), &v);
            assert!(
                [404, 409, 422].contains(&status.as_u16()),
                "{method} {path} accepted a foreign {place}: {status} {v}"
            );
        }
    }
    assert!(tried > 30, "only {tried} foreign references tried");
    // Lists, reports and every filter.
    for (method, path, _) in RULES.iter().filter(|r| r.0 == "GET" && !r.1.contains('{')) {
        for query in [
            "?per_page=200&limit=1000".to_owned(),
            "?q=ALPHAORG".into(),
            format!("?customer_id={}&party_id={}", a.id("customer"), a.id("customer")),
            format!("?warehouse_id={}", a.id("warehouse")),
            format!("?variant_id={}&supplier_id={}", a.id("variant"), a.id("supplier")),
            format!(
                "?user_id={}&category_id={}&territory_id={}",
                a.app.user,
                a.id("category"),
                a.id("territory")
            ),
            format!("?entity=orders&entity_id={}", a.id("order")),
        ] {
            let (status, v) = b.app.call(method, &format!("{path}{query}"), None, None).await;
            clean(&format!("{path}{query}"), &v);
            assert!(status == 200 || status == 404, "{path}{query}: {status} {v}");
            for id in a.ids.values() {
                assert!(!v.to_string().contains(id.as_str()), "{path}{query} lists a foreign id: {v}");
            }
        }
    }
    assert_eq!(before, a.fingerprint().await, "another tenant changed something");
    a.app.assert_books_consistent().await;
    a.app.assert_stock_value_booked().await;
    b.app.assert_books_consistent().await;
    b.app.assert_stock_value_booked().await;
}

/// Reusing another tenant's client-generated ids and keys must neither return nor disturb their records.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn replayed_ids_and_keys_do_not_cross_tenants(pool: PgPool) {
    let (a, b) = two_worlds(pool).await;
    for (path, theirs) in [("/orders", "order"), ("/payments", "payment"), ("/visits", "visit")] {
        let mut body = b.body("POST", path).unwrap();
        body["id"] = json!(a.id(theirs));
        let (status, v) = b.app.call("POST", path, None, Some(body)).await;
        assert!(status.is_client_error(), "{path}: {status} {v}");
        assert!(!v.to_string().contains("ALPHAORG"), "{v}");
    }
    let body = |w: &World| w.body("POST", "/stock/adjustments");
    let (_, one) = a.app.call("POST", "/stock/adjustments", Some("same-key"), body(&a)).await;
    let (status, two) = b.app.call("POST", "/stock/adjustments", Some("same-key"), body(&b)).await;
    assert_eq!(status, 201, "{two}");
    assert_ne!(one["id"], two["id"]);
}

/// Records of a colleague: what someone without the `_all` permissions can find out about them.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn colleagues_records_stay_private(pool: PgPool) {
    let w = World::new(TestApp::new(pool).await, "ALPHAORG").await;
    let (one, two) =
        (w.app.as_role("Medical Representative").await, w.app.as_role("Medical Representative").await);
    let secret = "SECRETNOTE";
    let mut o = w.body("POST", "/orders").unwrap();
    (o["id"], o["notes"]) = (json!(Uuid::now_v7()), json!(secret));
    let order = one.post("/orders", o.clone()).await;
    let mut v = w.body("POST", "/visits").unwrap();
    (v["order_id"], v["purpose"]) = (order["id"].clone(), json!(secret));
    one.post("/visits", v.clone()).await;
    let mut p = w.body("POST", "/payments").unwrap();
    p["notes"] = json!(secret);
    one.post("/payments", p.clone()).await;
    let order_path = format!("/orders/{}", order["id"].as_str().unwrap());

    two.fails("GET", &order_path, None, 404, "NOT_FOUND").await;
    two.fails("POST", &format!("{order_path}/cancel"), Some(json!({"reason": "x"})), 404, "NOT_FOUND").await;
    for path in [
        "/orders?per_page=200",
        "/orders?q=ORD",
        "/visits?per_page=200",
        "/sync/pull?limit=1000",
        &format!("/visits?user_id={}", one.user),
        &format!("/orders?customer_id={}", w.id("customer")),
    ] {
        let got = two.get(path).await.to_string();
        assert!(!got.contains(secret) && !got.contains(order["id"].as_str().unwrap()), "{path}: {got}");
    }
    // Replaying a colleague's id with their exact body or another one.
    for (path, body) in [("/orders", o), ("/visits", v.clone()), ("/payments", p)] {
        for body in [body.clone(), {
            let mut b = body;
            b["notes"] = json!("other");
            b
        }] {
            let (status, got) = two.call("POST", path, None, Some(body)).await;
            assert!(!got.to_string().contains(secret), "{path} replay: {status} {got}");
            assert!(status.is_client_error(), "{path} replay: {status} {got}");
        }
    }
    // A visit may not be attached to an order the caller cannot see.
    (v["id"], v["purpose"]) = (json!(Uuid::now_v7()), json!("x"));
    let (status, got) = two.call("POST", "/visits", None, Some(v)).await;
    assert!(status.is_client_error(), "visit on a colleague's order: {status} {got}");

    // Cashiers see their own bills only.
    let (c1, c2) = (w.app.as_role("Cashier").await, w.app.as_role("Cashier").await);
    let sale = json!({"id": Uuid::now_v7(), "items": [{"variant_id": w.id("variant"), "quantity": "1"}],
        "tenders": [{"method": "cash", "amount": "112"}]});
    let bill = c1.post("/pos/sales", sale.clone()).await;
    let path = format!("/invoices/{}", bill["invoice"]["id"].as_str().unwrap());
    c1.get(&path).await;
    c2.fails("GET", &path, None, 404, "NOT_FOUND").await;
    c1.fails("GET", &w.path("/invoices/{id}"), None, 404, "NOT_FOUND").await;
    assert_eq!(c2.get("/invoices").await["total"], 0);
    let (status, got) = c2.call("POST", "/pos/sales", None, Some(sale)).await;
    assert!(status.is_client_error(), "a colleague's bill came back: {got}");

    // Purchase cost and stock value are for those who may see purchases.
    for user in [&one, &c1] {
        for path in [
            "/products",
            "/stock?per_page=200",
            "/stock/movements",
            "/catalog",
            "/sync/pull?limit=1000",
            "/sync/stock",
        ] {
            let got = user.get(path).await.to_string();
            assert!(!got.contains("77.77"), "{path} shows the purchase cost: {got}");
        }
        for row in user.get("/stock?per_page=200").await["items"].as_array().unwrap() {
            assert_eq!(row["stock_value"].as_str().unwrap().parse::<f64>().unwrap(), 0.0, "{row}");
        }
    }
}

/// Every way a manager with `users.manage` could raise somebody (or themselves).
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn user_managers_cannot_raise_rights(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let hr = app.post("/roles", json!({"name": "HR", "permissions": ["users.read", "users.manage"]})).await;
    let user = app.as_role("HR").await;
    let roles = app.get("/roles").await;
    let owner = roles.as_array().unwrap().iter().find(|r| r["name"] == "Owner").unwrap()["id"].clone();
    let me = format!("/users/{}", user.user);
    let boss = format!("/users/{}", app.user);
    for (method, path, body) in [
        ("PUT", me.as_str(), json!({"full_name": "x", "role_id": owner, "is_active": true})),
        (
            "POST",
            "/users",
            json!({"email": "n@example.com", "full_name": "x", "password": PASSWORD, "role_id": owner}),
        ),
        ("POST", "/roles", json!({"name": "All", "permissions": ["*"]})),
        ("POST", "/roles", json!({"name": "All", "permissions": ["accounting.read"]})),
        (
            "PUT",
            &format!("/roles/{}", hr["id"].as_str().unwrap()),
            json!({"name": "HR", "permissions": ["users.manage", "org.manage"]}),
        ),
        ("PUT", &format!("/roles/{}", owner.as_str().unwrap()), json!({"name": "Owner", "permissions": []})),
        (
            "PUT",
            &boss,
            json!({"full_name": "x", "role_id": owner, "is_active": true, "password": "taken over 123"}),
        ),
        ("PUT", &boss, json!({"full_name": "x", "role_id": owner, "is_active": false})),
        ("PUT", &boss, json!({"full_name": "x", "role_id": hr["id"], "is_active": true})),
    ] {
        let (status, v) = user.call(method, path, None, Some(body)).await;
        assert!([403, 409, 422].contains(&status.as_u16()), "{method} {path}: {status} {v}");
    }
}
