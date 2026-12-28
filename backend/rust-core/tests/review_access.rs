//! Second review of the QA fixes: login limit, sessions, database settings, closing date. These pass;
//! `review_access_open.rs` holds the tests of defects that are still open.
mod common;

use axum::{Router, body::Body, http::Request};
use businessos_server::{auth::hash_password, db::Db};
use common::{PASSWORD, TestApp, send};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// (status, refresh token) of a native client.
async fn auth(r: &Router, path: &str, body: Value) -> (u16, String) {
    let req = Request::post(format!("/api/v1/auth/{path}"))
        .header("content-type", "application/json")
        .header("x-client-type", "native");
    let (status, _, v) = send(r, req.body(Body::from(body.to_string())).unwrap()).await;
    (status.as_u16(), v["refresh_token"].as_str().unwrap_or_default().into())
}

async fn login(r: &Router, email: &str, password: &str) -> (u16, String) {
    auth(r, "login", json!({"email": email, "password": password})).await
}

struct Worker {
    id: Uuid,
    email: String,
    role: Uuid,
}

/// Creates a cashier without signing in.
async fn cashier(a: &TestApp, hash: &str) -> Worker {
    let id = Uuid::now_v7();
    let email = format!("{id}@example.com");
    let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
    let role: Uuid = sqlx::query_scalar(
        "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id)
         SELECT $1, organization_id, $2, 'Cashier', $3, id FROM roles WHERE name = 'Cashier' RETURNING role_id",
    )
    .bind(id)
    .bind(&email)
    .bind(hash)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Worker { id, email, role }
}

fn update(w: &Worker, active: bool, password: Option<&str>) -> Value {
    json!({"full_name": "Cashier", "role_id": w.role, "is_active": active, "password": password})
}

/// Logins that overlap a password reset or a deactivation either fail or are ended by it.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn logins_racing_a_reset_leave_no_session(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let hash = hash_password(PASSWORD.into()).await.unwrap();
    let (mut early, mut late) = (0, 0);
    for round in 0..80u64 {
        let router = common::router(&a.pool); // a fresh login limiter
        let w = cashier(&a, &hash).await;
        let logins: Vec<_> = (0..4)
            .map(|n| {
                let (r, email) = (router.clone(), w.email.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(n * 4)).await;
                    login(&r, &email, PASSWORD).await
                })
            })
            .collect();
        tokio::time::sleep(std::time::Duration::from_millis(round % 40)).await;
        let body =
            if round % 2 == 0 { update(&w, false, None) } else { update(&w, true, Some("a new password")) };
        a.put(&format!("/users/{}", w.id), body).await;
        for l in logins {
            let (status, token) = l.await.unwrap();
            if status != 200 {
                assert_eq!(status, 401);
                late += 1;
                continue;
            }
            early += 1;
            let (status, _) = auth(&router, "refresh", json!({"refresh_token": token})).await;
            assert_eq!(status, 401, "round {round}: a session survived");
        }
    }
    println!("{early} logins before the change, {late} after");
    assert!(early > 0 && late > 0, "the race never happened: {early} {late}");
}

/// Signing out while refreshing, also with the token from before the refresh, ends the session.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn logout_racing_refreshes_ends_the_session(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let hash = hash_password(PASSWORD.into()).await.unwrap();
    for round in 0..100 {
        let w = cashier(&a, &hash).await;
        let (_, first) = login(&a.router, &w.email, PASSWORD).await;
        let body = json!({"refresh_token": first});
        let refreshes: Vec<_> = (0..3)
            .map(|_| {
                let (r, b) = (a.router.clone(), body.clone());
                tokio::spawn(async move { auth(&r, "refresh", b).await })
            })
            .collect();
        assert_eq!(auth(&a.router, "logout", body).await.0, 204);
        for r in refreshes {
            let (status, token) = r.await.unwrap();
            if status == 200 {
                let (status, _) = auth(&a.router, "refresh", json!({"refresh_token": token})).await;
                assert_eq!(status, 401, "round {round}: a session survived");
            }
        }
    }
}

/// Signing in to one's own account neither resets the victim's counter nor adds to the address's.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn own_logins_buy_no_extra_guesses(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let own = cashier(&a, &hash_password(PASSWORD.into()).await.unwrap()).await;
    let (mut per_account, mut per_address) = (0, 0);
    for n in 0..15 {
        per_account +=
            (login(&a.router, "owner@example.com", &format!("guess number {n}")).await.0 == 401) as u32;
        assert_eq!(login(&a.router, &own.email, PASSWORD).await.0, 200);
    }
    assert_eq!(per_account, 10);
    for n in 0..120 {
        per_address +=
            (login(&a.router, &format!("u{n}@example.com"), "a wrong guess").await.0 == 401) as u32;
        if n < 80 {
            assert_eq!(login(&a.router, &own.email, PASSWORD).await.0, 200);
        }
    }
    // The five refused guesses above counted for the address too.
    assert_eq!(per_address, 85);
}

/// The connection option is added to those in the URL, and tenant transactions are limited in time.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn connection_settings(pool: PgPool) {
    let name: String = sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    let base = std::env::var("DATABASE_URL").unwrap();
    let base = format!("{}/{name}", base.rsplit_once('/').unwrap().0);
    for extra in ["?options=-c%20work_mem%3D5MB", "?options[work_mem]=5MB"] {
        let db = Db::connect(&format!("{base}{extra}"), 1).await.unwrap();
        let show = async |sql: &'static str| -> String {
            sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
        };
        assert_eq!(show("SHOW work_mem").await, "5MB");
        assert_eq!(show("SHOW plan_cache_mode").await, "force_custom_plan");
        // Migrations use the plain pool and may take longer.
        assert_eq!(show("SHOW statement_timeout").await, "0");
        let mut tx = db.tenant(Uuid::now_v7()).await.unwrap();
        let limit: String = sqlx::query_scalar("SHOW statement_timeout").fetch_one(&mut *tx).await.unwrap();
        assert_eq!(limit, "1min");
        drop(tx);
        assert_eq!(show("SHOW statement_timeout").await, "0");
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn closing_date_rules(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let path = "/accounting/closed-period";
    assert_eq!(a.get(path).await, json!({"closed_until": null}));
    let today = chrono::Utc::now().date_naive() + chrono::Days::new(1); // tomorrow at the latest in India
    a.fails("PUT", path, Some(json!({"closed_until": today})), 422, "VALIDATION_FAILED").await;
    let accountant = a.as_role("Accountant").await;
    accountant.put(path, json!({"closed_until": "2026-03-31"})).await;
    let manager = a.as_role("Sales Manager").await;
    manager.fails("PUT", path, Some(json!({"closed_until": null})), 403, "FORBIDDEN").await;
    manager.fails("GET", path, None, 403, "FORBIDDEN").await;
    // Another organization's books are not affected.
    let b = TestApp::register(a.router.clone(), a.pool.clone(), "other@example.com").await;
    assert_eq!(b.get(path).await, json!({"closed_until": null}));
    assert_eq!(a.get(path).await, json!({"closed_until": "2026-03-31"}));
    // Saving the organization's settings does not open the books again.
    let org = a.get("/organization").await;
    a.put("/organization", org).await;
    assert_eq!(a.get(path).await, json!({"closed_until": "2026-03-31"}));
    a.put(path, json!({"closed_until": null})).await;
    let log = a.get(&format!("/audit-log?entity=organization&entity_id={}", a.org)).await;
    let changes: Vec<_> =
        log["items"].as_array().unwrap().iter().filter(|e| e["action"] == "books.closed").collect();
    assert_eq!(changes.len(), 2, "{log}");
}
