//! QA: sessions, tokens, rate limiting and cross-origin rules, driven through the real router.
mod common;

use axum::{Router, body::Body, http::Request};
use businessos_server::{AppState, app, config::Config, db::Db};
use common::{PASSWORD, TestApp, send};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const SECRET: &str = "test-secret-test-secret-test-secret";

fn post(path: &str) -> axum::http::request::Builder {
    Request::post(format!("/api/v1/auth/{path}")).header("content-type", "application/json")
}

async fn login(r: &Router, email: &str, password: &str) -> u16 {
    let body = json!({"email": email, "password": password});
    send(r, post("login").body(body.to_string().into()).unwrap()).await.0.as_u16()
}

/// (status, refresh token) of a native client.
async fn native(r: &Router, path: &str, body: Value) -> (u16, String) {
    let req = post(path).header("x-client-type", "native");
    let (status, _, v) = send(r, req.body(body.to_string().into()).unwrap()).await;
    (status.as_u16(), v["refresh_token"].as_str().unwrap_or_default().into())
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn failed_logins_are_counted_whatever_the_spelling_or_header(pool: PgPool) {
    let a = TestApp::new(pool).await;
    for n in 0..10 {
        let email =
            ["owner@example.com", "OWNER@example.com", " Owner@Example.COM ", "owner@example.com\t"][n % 4];
        let body = json!({"email": email, "password": "wrong password"});
        let req = post("login").header("x-forwarded-for", format!("10.0.0.{n}"));
        let (status, ..) = send(&a.router, req.body(body.to_string().into()).unwrap()).await;
        assert_eq!(status, 401);
    }
    assert_eq!(login(&a.router, "owner@example.com", PASSWORD).await, 429);
    // Unknown accounts behave the same, so the limit does not reveal who exists.
    for _ in 0..10 {
        assert_eq!(login(&a.router, "nobody@example.com", PASSWORD).await, 401);
    }
    assert_eq!(login(&a.router, "nobody@example.com", PASSWORD).await, 429);
}

/// Attempts that arrive together must share the limit of ten.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Open defect QA-01: the limiter counts a failure only after the slow hash, so parallel guesses all pass.
async fn parallel_logins_share_the_limit(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let tries = (0..60).map(|n| {
        let r = a.router.clone();
        tokio::spawn(async move { login(&r, "owner@example.com", &format!("wrong password {n}")).await })
    });
    let mut checked = 0;
    for t in tries.collect::<Vec<_>>() {
        checked += (t.await.unwrap() == 401) as u32;
    }
    assert!(checked <= 10, "{checked} passwords were verified in one window");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn forged_and_stale_tokens_are_refused(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let b = TestApp::register(a.router.clone(), a.pool.clone(), "other@example.com").await;
    let now = chrono::Utc::now().timestamp();
    let sign = |alg, secret: &str, claims: Value| {
        jsonwebtoken::encode(
            &Header::new(alg),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes()).unwrap(),
        )
        .unwrap()
    };
    let claims = |org: Uuid, exp: i64, aud: &str| json!({"sub": a.user, "org": org, "exp": exp, "aud": aud});
    let good = sign(Algorithm::HS256, SECRET, claims(a.org, now + 600, "businessos"));
    let me = |token: String| {
        let user = TestApp { token, ..a.clone() };
        async move { user.call("GET", "/auth/me", None, None).await.0.as_u16() }
    };
    assert_eq!(me(good.clone()).await, 200);
    let mut parts: Vec<&str> = good.split('.').collect();
    parts[0] = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0";
    let bad = [
        (
            "other secret",
            sign(
                Algorithm::HS256,
                "another-secret-another-secret-123",
                claims(a.org, now + 600, "businessos"),
            ),
        ),
        ("expired", sign(Algorithm::HS256, SECRET, claims(a.org, now - 60, "businessos"))),
        ("audience", sign(Algorithm::HS256, SECRET, claims(a.org, now + 600, "other"))),
        ("algorithm", sign(Algorithm::HS512, SECRET, claims(a.org, now + 600, "businessos"))),
        ("user of another tenant", sign(Algorithm::HS256, SECRET, claims(b.org, now + 600, "businessos"))),
        (
            "no expiry",
            sign(Algorithm::HS256, SECRET, json!({"sub": a.user, "org": a.org, "aud": "businessos"})),
        ),
        (
            "no audience",
            sign(Algorithm::HS256, SECRET, json!({"sub": a.user, "org": a.org, "exp": now + 600})),
        ),
        ("alg none", parts.join(".")),
        ("alg none, no signature", format!("{}.{}.", parts[0], parts[1])),
    ];
    for (what, token) in bad {
        assert_eq!(me(token).await, 401, "{what}");
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stolen_refresh_tokens_and_ended_sessions(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let user = a.as_role("Cashier").await;
    let email: String = sqlx_email(&a, user.user).await;
    let creds = json!({"email": email, "password": PASSWORD});
    let (_, first) = native(&a.router, "login", creds.clone()).await;
    let (s, second) = native(&a.router, "refresh", json!({"refresh_token": first})).await;
    assert_eq!(s, 200);
    // After the grace period a spent token ends the whole family.
    let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
    sqlx::query(
        "UPDATE refresh_tokens SET used_at = used_at - interval '61 seconds' WHERE used_at IS NOT NULL",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(native(&a.router, "refresh", json!({"refresh_token": first})).await.0, 401);
    assert_eq!(native(&a.router, "refresh", json!({"refresh_token": second})).await.0, 401);

    // A password reset and a deactivation end every session at once.
    let (_, t) = native(&a.router, "login", creds.clone()).await;
    let role =
        a.get("/roles").await.as_array().unwrap().iter().find(|r| r["name"] == "Cashier").unwrap()["id"]
            .clone();
    let edit = |active: bool, password: Value| json!({"full_name": "x", "role_id": role, "is_active": active, "password": password});
    a.put(&format!("/users/{}", user.user), edit(true, json!("a new password 1"))).await;
    assert_eq!(native(&a.router, "refresh", json!({"refresh_token": t})).await.0, 401);
    a.put(&format!("/users/{}", user.user), edit(false, Value::Null)).await;
    assert_eq!(user.call("GET", "/catalog", None, None).await.0, 401);
    assert_eq!(login(&a.router, &email, "a new password 1").await, 401);

    // A browser cannot be made to send a token in the body, nor a native client one in a cookie.
    let (_, t) =
        native(&a.router, "login", json!({"email": "owner@example.com", "password": PASSWORD})).await;
    let body = json!({"refresh_token": t}).to_string();
    assert_eq!(send(&a.router, post("refresh").body(body.into()).unwrap()).await.0, 401);
    let req = post("refresh").header("x-client-type", "native").header("cookie", format!("bos_refresh={t}"));
    assert_eq!(send(&a.router, req.body("{}".into()).unwrap()).await.0, 401);
}

async fn sqlx_email(a: &TestApp, user: Uuid) -> String {
    let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
    sqlx::query_scalar("SELECT email FROM users WHERE id = $1").bind(user).fetch_one(&mut *tx).await.unwrap()
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn other_origins_get_no_access(pool: PgPool) {
    let config = Config {
        database_url: String::new(),
        bind: String::new(),
        jwt_secret: SECRET.into(),
        allowed_origins: vec!["https://erp.example.com".into()],
        secure_cookies: true,
        allow_signup: false,
        trust_proxy: false,
        db_max_connections: 5,
    };
    let r = app(AppState::new(Db::new(pool), config));
    for (origin, ok) in [
        ("https://erp.example.com", true),
        ("https://erp.example.com.evil.test", false),
        ("http://erp.example.com", false),
        ("null", false),
    ] {
        let req = Request::builder()
            .method("OPTIONS")
            .uri("/api/v1/auth/refresh")
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "content-type");
        let (_, h, _) = send(&r, req.body(Body::empty()).unwrap()).await;
        assert_eq!(h.contains_key("access-control-allow-origin"), ok, "{origin}: {h:?}");
    }
    // A cross-site form can only send these types; JSON routes must refuse them.
    for kind in ["text/plain", "application/x-www-form-urlencoded", "multipart/form-data; boundary=x"] {
        let req = Request::post("/api/v1/auth/login").header("content-type", kind);
        let body = json!({"email": "a@example.com", "password": PASSWORD}).to_string();
        let (status, ..) = send(&r, req.body(body.into()).unwrap()).await;
        assert!([415, 422].contains(&status.as_u16()), "{kind}: {status}");
    }
    let body = json!({"organization_name": "x", "state_code": "24", "full_name": "x", "email": "a@example.com", "password": PASSWORD});
    let (status, ..) = send(&r, post("register").body(body.to_string().into()).unwrap()).await;
    assert_eq!(status, 403, "sign-up is off");
}

/// Logging out while a refresh is under way must not leave a working session behind.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Open defect QA-08: revoking a session family misses a token that a concurrent refresh is just issuing.
async fn logout_racing_a_refresh(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let mut survived = 0;
    for _ in 0..25 {
        let creds = json!({"email": "owner@example.com", "password": PASSWORD});
        let (_, t) = native(&a.router, "login", creds).await;
        let body = json!({"refresh_token": t});
        let (refreshed, _) = tokio::join!(
            native(&a.router, "refresh", body.clone()),
            native(&a.router, "logout", body.clone())
        );
        if refreshed.0 == 200 {
            survived +=
                (native(&a.router, "refresh", json!({"refresh_token": refreshed.1})).await.0 == 200) as u32;
        }
    }
    assert_eq!(survived, 0, "sessions that outlived their logout");
}
