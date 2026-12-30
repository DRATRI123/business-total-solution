//! Independent review of the second round of access fixes: locks, closing the books, roles and the pull cursor.
mod common;
mod sales_support;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use axum::{Router, body::Body, http::Request};
use businessos_server::{auth::hash_password, db::Db};
use common::{PASSWORD, TestApp, send};
use sales_support::{Shop, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn auth(r: &Router, path: &str, body: Value) -> (u16, Value) {
    let req = Request::post(format!("/api/v1/auth/{path}"))
        .header("content-type", "application/json")
        .header("x-client-type", "native");
    let (status, _, v) = send(r, req.body(Body::from(body.to_string())).unwrap()).await;
    (status.as_u16(), v)
}

/// Everything that locks users, roles and sessions at once, for the same few users. Nothing may fail with RETRY
/// or 5xx, and whoever was deactivated last has no session left.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn sessions_users_and_roles_at_once(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let hash = hash_password(PASSWORD.into()).await.unwrap();
    let role = a.post("/roles", json!({"name": "Hand", "permissions": ["orders.read"]})).await["id"].clone();
    let role: Uuid = role.as_str().unwrap().parse().unwrap();
    let mut users = vec![];
    for n in 0..3 {
        let (id, email) = (Uuid::now_v7(), format!("hand{n}@example.com"));
        let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
        sqlx::query(
            "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id) VALUES ($1,$2,$3,'H',$4,$5)",
        )
        .bind(id)
        .bind(a.org)
        .bind(&email)
        .bind(&hash)
        .bind(role)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        users.push((id, email));
    }
    let until = Instant::now() + Duration::from_secs(20);
    let mut tasks = vec![];
    for (id, email) in users.clone() {
        for worker in 0..2 {
            // The user: sign in, refresh the same token twice at once, sign out.
            let (r, email) = (a.router.clone(), email.clone());
            tasks.push(tokio::spawn(async move {
                let mut seen: Vec<(String, u16, String)> = vec![];
                while Instant::now() < until {
                    let (code, v) = auth(&r, "login", json!({"email": email, "password": PASSWORD})).await;
                    seen.push(("login".into(), code, v.to_string()));
                    let token = json!({"refresh_token": v["refresh_token"]});
                    if code != 200 {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        continue;
                    }
                    let ((c1, v1), (c2, v2), (c3, v3)) = tokio::join!(
                        auth(&r, "refresh", token.clone()),
                        auth(&r, "refresh", token.clone()),
                        async {
                            tokio::time::sleep(Duration::from_millis(worker * 3)).await;
                            auth(&r, "logout", token.clone()).await
                        }
                    );
                    seen.push(("refresh".into(), c1, v1.to_string()));
                    seen.push(("refresh".into(), c2, v2.to_string()));
                    seen.push(("logout".into(), c3, v3.to_string()));
                }
                seen
            }));
        }
        // The owner: deactivate and activate.
        let a = a.clone();
        tasks.push(tokio::spawn(async move {
            let mut seen = vec![];
            let mut active = false;
            while Instant::now() < until {
                let body = json!({"full_name": "H", "role_id": role, "is_active": active});
                let (code, v) = a.call("PUT", &format!("/users/{id}"), None, Some(body)).await;
                seen.push(("user".to_owned(), code.as_u16(), v.to_string()));
                active = !active;
            }
            seen
        }));
    }
    // The owner also edits the role that all of them hold.
    let owner = a.clone();
    tasks.push(tokio::spawn(async move {
        let mut seen = vec![];
        let mut n = 0;
        while Instant::now() < until {
            n += 1;
            let permissions = if n % 2 == 0 { json!(["orders.read"]) } else { json!(["products.read"]) };
            let body = json!({"name": "Hand", "permissions": permissions});
            let (code, v) = owner.call("PUT", &format!("/roles/{role}"), None, Some(body)).await;
            seen.push(("role".to_owned(), code.as_u16(), v.to_string()));
        }
        seen
    }));
    let mut counts: BTreeMap<(String, u16), u32> = BTreeMap::new();
    let mut wrong = vec![];
    for t in tasks {
        for (what, code, text) in t.await.unwrap() {
            if !matches!(code, 200 | 204 | 401 | 429) {
                wrong.push(format!("{what} {code} {text}"));
            }
            *counts.entry((what, code)).or_default() += 1;
        }
    }
    println!("{counts:?}");
    assert!(wrong.is_empty(), "{} unexpected: {:?}", wrong.len(), &wrong[..wrong.len().min(3)]);
    for (id, _) in &users {
        a.put(&format!("/users/{id}"), json!({"full_name": "H", "role_id": role, "is_active": false})).await;
    }
    let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM refresh_tokens WHERE user_id <> $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(a.user)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(left, 0, "sessions of deactivated users");
}

/// A counter sale posts (shared lock) and then numbers its receipt; a payment numbers first and then posts.
/// Somebody closing the books queues between them.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn closing_the_books_during_business(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("Balm", "0", "10", true).await;
    shop.stock(v, None, "100000", "1").await;
    let debtor = shop.customer("Asha", "24", None, 30).await;
    let until = Instant::now() + Duration::from_secs(20);
    let mut tasks = vec![];
    for n in 0..5 {
        let a = shop.app.clone();
        tasks.push(tokio::spawn(async move {
            let mut seen = vec![];
            while Instant::now() < until {
                let (path, body) = match n {
                    0 | 1 => (
                        "/pos/sales",
                        json!({"id": Uuid::now_v7(), "items": [line(v, "1")], "tenders": [{"method": "cash", "amount": "10"}]}),
                    ),
                    _ => (
                        "/payments",
                        json!({"id": Uuid::now_v7(), "direction": "in", "party_id": debtor, "method": "cash", "amount": "5"}),
                    ),
                };
                let began = Instant::now();
                let (code, v) = a.call("POST", path, None, Some(body)).await;
                seen.push((path, code.as_u16(), began.elapsed(), v.to_string()));
            }
            seen
        }));
    }
    let a = shop.app.clone();
    tasks.push(tokio::spawn(async move {
        let mut seen = vec![];
        let mut n = 0;
        while Instant::now() < until {
            n += 1;
            let day = if n % 2 == 0 { json!(null) } else { json!("2026-03-31") };
            let began = Instant::now();
            let (code, v) =
                a.call("PUT", "/accounting/closed-period", None, Some(json!({"closed_until": day}))).await;
            seen.push(("close", code.as_u16(), began.elapsed(), v.to_string()));
        }
        seen
    }));
    let mut counts: BTreeMap<(&str, u16), (u32, Duration)> = BTreeMap::new();
    let mut wrong = vec![];
    for t in tasks {
        for (what, code, took, text) in t.await.unwrap() {
            let c = counts.entry((what, code)).or_default();
            *c = (c.0 + 1, c.1.max(took));
            if code >= 300 {
                wrong.push(format!("{what} {code} {text}"));
            }
        }
    }
    println!("(count, slowest): {counts:?}");
    assert!(wrong.is_empty(), "{} failed: {:?}", wrong.len(), &wrong[..wrong.len().min(3)]);
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// Only an explicit date or null changes the closing date.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn odd_closing_dates_are_refused(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let path = "/accounting/closed-period";
    a.put(path, json!({"closed_until": "2026-03-31"})).await;
    for body in [
        json!({}),
        json!({"closed_untill": null}),
        json!({"closedUntil": "2026-04-30"}),
        json!({"closed_until": ""}),
        json!({"closed_until": 0}),
        json!({"closed_until": "31-03-2026"}),
        json!({"closed_until": "2026-02-30"}),
        json!({"closed_until": "2999-01-01"}),
        json!({"closed_until": ["2026-03-31"]}),
        json!([]),
        json!(null),
        json!("2026-04-30"),
    ] {
        let (code, v) = a.call("PUT", path, None, Some(body.clone())).await;
        assert!((400..500).contains(&code.as_u16()), "{body}: {code} {v}");
        assert_eq!(a.get(path).await["closed_until"], "2026-03-31", "{body}");
    }
    let (code, _) = a.call("PUT", path, None, None).await;
    assert!(code.is_client_error());
    // Refused for everyone whose role does not hold it, and at once when it is taken away.
    let role = a
        .post("/roles", json!({"name": "Closer", "permissions": ["accounting.read", "accounting.close"]}))
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let closer = a.as_role("Closer").await;
    closer.put(path, json!({"closed_until": "2026-04-30"})).await;
    a.put(&format!("/roles/{role}"), json!({"name": "Closer", "permissions": ["accounting.read"]})).await;
    closer.fails("PUT", path, Some(json!({"closed_until": null})), 403, "FORBIDDEN").await;
    assert_eq!(closer.get(path).await["closed_until"], "2026-04-30");
}

/// A cursor cannot be edited to see what the role may not, and swapping one permission for another starts afresh.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn cursors_follow_the_role(pool: PgPool) {
    let a = TestApp::new(pool).await;
    for n in 0..5 {
        a.post("/customers", json!({"code": format!("C{n}"), "name": "C", "customer_type": "retailer", "state_code": "24",
            "credit_days": 0, "status": "approved", "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}))
            .await;
        a.post("/products", json!({"name": format!("P{n}"), "gst_rate": "12", "unit": "pcs", "track_batches": false,
            "is_active": true, "variants": [{"sku": format!("S{n}"), "name": "", "sale_price": "100",
            "sale_price_includes_tax": false, "purchase_price": "1", "reorder_level": "0", "is_active": true}]}))
            .await;
    }
    let role =
        a.post("/roles", json!({"name": "Hand", "permissions": ["customers.read"]})).await["id"].clone();
    let path = format!("/roles/{}", role.as_str().unwrap());
    let hand = a.as_role("Hand").await;
    // Older transactions elsewhere in the cluster hold the feed back for a moment.
    let mut first = json!(null);
    for _ in 0..100 {
        first = hand.get("/sync/pull?limit=1000").await;
        if first["changes"].as_array().unwrap().iter().filter(|c| c["entity"] == "customer").count() >= 6 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let kinds = |v: &Value| -> BTreeSet<String> {
        v["changes"].as_array().unwrap().iter().map(|c| c["entity"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(kinds(&first), BTreeSet::from(["customer".to_owned()]));
    let page = hand.get("/sync/pull?limit=2").await;
    let cursor = page["cursor"].as_str().unwrap().to_owned();
    let (stem, held) = cursor.rsplit_once(':').unwrap();
    let held: u32 = held.parse().unwrap();
    for mask in 0..64 {
        let (code, v) =
            hand.call("GET", &format!("/sync/pull?limit=1000&cursor={stem}:{mask}"), None, None).await;
        if mask == held {
            assert_eq!(code, 200);
            assert_eq!(kinds(&v), BTreeSet::from(["customer".to_owned()]));
        } else {
            assert_eq!((code.as_u16(), v["error"]["code"].as_str()), (409, Some("SYNC_RESET")), "{mask}");
        }
    }
    // Same number of permissions, another one, in the middle of paging.
    a.put(&path, json!({"name": "Hand", "permissions": ["products.read"]})).await;
    hand.fails("GET", &format!("/sync/pull?limit=2&cursor={cursor}"), None, 409, "SYNC_RESET").await;
    let mut got = BTreeSet::new();
    let mut at = String::new();
    for _ in 0..50 {
        let v = hand.get(&format!("/sync/pull?limit=2{at}")).await;
        for c in v["changes"].as_array().unwrap() {
            assert_eq!(c["entity"], "catalog_item");
            got.insert(c["id"].to_string());
        }
        at = format!("&cursor={}", v["cursor"].as_str().unwrap());
        if v["has_more"] == false {
            break;
        }
    }
    assert_eq!(got.len(), 5);
    // No permission at all: an empty feed whose cursor still works.
    a.put(&path, json!({"name": "Hand", "permissions": []})).await;
    let v = hand.get("/sync/pull").await;
    assert_eq!((v["changes"].as_array().unwrap().len(), &v["has_more"]), (0, &json!(false)));
    hand.get(&format!("/sync/pull?cursor={}", v["cursor"].as_str().unwrap())).await;
    for bad in ["%00", "::::", "%F0%9F%98%80", "x:1:2:3", "0:0:0:0"] {
        let (code, _) = hand.call("GET", &format!("/sync/pull?cursor={bad}"), None, None).await;
        assert_eq!(code, 409, "{bad}");
    }
}

/// Whoever can be created can sign in: the login refuses addresses above 254 characters.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn accounts_with_long_addresses_can_sign_in(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let role =
        a.get("/roles").await.as_array().unwrap().iter().find(|r| r["name"] == "Cashier").unwrap()["id"]
            .clone();
    for length in [60, 200, 254, 255, 400] {
        let email = format!("{}@{}.example.com", "a".repeat(40), "b".repeat(length - 53));
        assert_eq!(email.len(), length);
        let body = json!({"email": email, "full_name": "L", "password": PASSWORD, "role_id": role});
        let (code, _) = a.call("POST", "/users", None, Some(body)).await;
        if code == 201 {
            let (login, _) = auth(&a.router, "login", json!({"email": email, "password": PASSWORD})).await;
            assert_eq!(login, 200, "created with {length} characters but can never sign in");
        }
    }
}
