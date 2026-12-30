mod common;
use axum::http::Request;
use common::*;
use serde_json::json;
use sqlx::PgPool;

fn post(path: &str, cookie: Option<&str>, body: serde_json::Value) -> Request<axum::body::Body> {
    let mut r = Request::post(format!("/api/v1{path}")).header("content-type", "application/json");
    if let Some(c) = cookie {
        r = r.header("cookie", c);
    }
    r.body(body.to_string().into()).unwrap()
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn login_refresh_rotation_and_reuse_detection(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let creds = json!({"email": "OWNER@example.com", "password": PASSWORD});
    let (status, headers, body) = send(&app.router, post("/auth/login", None, creds)).await;
    assert_eq!(status, 200);
    assert!(body["refresh_token"].is_null(), "browsers must not see the token in JSON");
    let set = headers["set-cookie"].to_str().unwrap().to_owned();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && set.contains("Secure"), "{set}");
    let first = set.split(';').next().unwrap().to_owned();

    let (status, headers, _) = send(&app.router, post("/auth/refresh", Some(&first), json!({}))).await;
    assert_eq!(status, 200);
    let second = headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
    assert_ne!(first, second);

    let mut tx = businessos_server::db::Db::new(app.pool.clone()).tenant(app.org).await.unwrap();
    sqlx::query("UPDATE refresh_tokens SET used_at = now() - interval '2 minutes' WHERE used_at IS NOT NULL")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // replaying the spent token kills the whole family, including the newest token
    assert_eq!(send(&app.router, post("/auth/refresh", Some(&first), json!({}))).await.0, 401);
    assert_eq!(send(&app.router, post("/auth/refresh", Some(&second), json!({}))).await.0, 401);
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn failed_logins_are_uniform_and_rate_limited(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let attempt =
        |email: &str| post("/auth/login", None, json!({"email": email, "password": "wrong password"}));
    let (s1, _, b1) = send(&app.router, attempt("owner@example.com")).await;
    let (s2, _, b2) = send(&app.router, attempt("nobody@example.com")).await;
    assert_eq!((s1.as_u16(), &b1), (401, &b2));
    assert_eq!(s1, s2);
    for _ in 0..9 {
        send(&app.router, attempt("owner@example.com")).await;
    }
    let right = post("/auth/login", None, json!({"email": "owner@example.com", "password": PASSWORD}));
    assert_eq!(send(&app.router, right).await.0, 429);
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn deactivated_users_lose_access_immediately(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let mr = app.as_role("Medical Representative").await;
    assert_eq!(mr.get("/auth/me").await["user"]["role_name"], "Medical Representative");
    let mut tx = businessos_server::db::Db::new(app.pool.clone()).tenant(app.org).await.unwrap();
    sqlx::query("UPDATE users SET is_active = false WHERE id = $1")
        .bind(mr.user)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    mr.fails("GET", "/auth/me", None, 401, "UNAUTHORIZED").await;
    let forged = TestApp { token: format!("{}x", app.token), ..app };
    forged.fails("GET", "/auth/me", None, 401, "UNAUTHORIZED").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn tenants_are_isolated_by_the_database_itself(pool: PgPool) {
    let a = TestApp::new(pool.clone()).await;
    let b = TestApp::register(a.router.clone(), pool.clone(), "other@example.com").await;
    let db = businessos_server::db::Db::new(pool.clone());
    let mut tx = db.tenant(b.org).await.unwrap();
    // No WHERE clause: row level security alone must hide the other tenant.
    let orgs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT DISTINCT organization_id FROM users UNION SELECT organization_id FROM parties UNION SELECT id FROM organizations")
        .fetch_all(&mut *tx).await.unwrap();
    assert_eq!(orgs, vec![b.org]);
    let smuggled =
        sqlx::query("INSERT INTO categories (id, organization_id, name) VALUES (gen_random_uuid(), $1, 'x')")
            .bind(a.org)
            .execute(&mut *tx)
            .await;
    assert!(smuggled.is_err(), "WITH CHECK must reject rows of another tenant");
    drop(tx);
    let unscoped: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&pool).await.unwrap();
    assert_eq!(unscoped, 0, "without a tenant nothing is visible");
}
