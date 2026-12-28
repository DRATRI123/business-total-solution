mod common;
use axum::http::Request;
use common::{PASSWORD, TestApp, send};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn role_id(app: &TestApp, name: &str) -> Value {
    let roles = app.get("/roles").await;
    roles.as_array().unwrap().iter().find(|r| r["name"] == name).unwrap()["id"].clone()
}

fn user(email: &str, role: &Value) -> Value {
    json!({"email": email, "full_name": "Some One", "phone": "+91 98250 12345", "password": PASSWORD, "role_id": role, "territory_id": null})
}

async fn login(app: &TestApp, email: &str, password: &str) -> (u16, Value) {
    let req = Request::post("/api/v1/auth/login")
        .header("content-type", "application/json")
        .header("x-client-type", "native")
        .body(json!({"email": email, "password": password}).to_string().into())
        .unwrap();
    let (status, _, v) = send(&app.router, req).await;
    (status.as_u16(), v)
}

async fn signed_in(app: &TestApp, email: &str) -> TestApp {
    let (status, v) = login(app, email, PASSWORD).await;
    assert_eq!(status, 200, "{v}");
    TestApp { token: v["access_token"].as_str().unwrap().into(), ..app.clone() }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn organization_profile(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let body = |state: &str, gstin: &str| {
        json!({"name": " Acme ", "legal_name": "", "gstin": gstin, "state_code": state,
        "address": "Pune", "phone": null, "email": "a@example.com"})
    };
    let v = app.put("/organization", body("27", "27aapfu0939f1zv")).await;
    assert_eq!(
        (&v["name"], &v["gstin"], &v["legal_name"]),
        (&json!("Acme"), &json!("27AAPFU0939F1ZV"), &Value::Null)
    );
    assert_eq!(app.get("/organization").await, v);
    let e = app
        .fails("PUT", "/organization", Some(body("24", "27AAPFU0939F1ZV")), 422, "VALIDATION_FAILED")
        .await;
    assert!(e["error"]["fields"]["gstin"].is_string());
    let cashier = app.as_role("Cashier").await;
    cashier.get("/organization").await;
    cashier.fails("PUT", "/organization", Some(body("27", "27AAPFU0939F1ZV")), 403, "FORBIDDEN").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn users_lifecycle_and_session_revocation(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let cashier = role_id(&app, "Cashier").await;
    let u = app.post("/users", user("Till@Example.com", &cashier)).await;
    assert_eq!((&u["email"], &u["role_name"]), (&json!("till@example.com"), &json!("Cashier")));
    assert!(u.get("password_hash").is_none());
    app.fails("POST", "/users", Some(user("till@example.com", &cashier)), 409, "DUPLICATE").await;
    app.fails("POST", "/users", Some(user("nope", &cashier)), 422, "VALIDATION_FAILED").await;
    app.fails("POST", "/users", Some(user("x@example.com", &json!(Uuid::now_v7()))), 404, "NOT_FOUND").await;
    let found = app.get("/users?q=till@").await;
    assert_eq!((found["total"].as_i64(), found["items"][0]["id"].clone()), (Some(1), u["id"].clone()));
    assert_eq!(app.get("/users?q=%25").await["total"], 0, "wildcards are literal");

    let till = signed_in(&app, "till@example.com").await;
    till.fails("GET", "/users", None, 403, "FORBIDDEN").await;
    let (_, session) = login(&app, "till@example.com", PASSWORD).await;
    let path = format!("/users/{}", u["id"].as_str().unwrap());
    let update = |active: bool, password: Value| {
        json!({"full_name": "Till", "phone": null, "role_id": cashier,
        "territory_id": null, "is_active": active, "password": password})
    };
    app.put(&path, update(true, json!("another long password"))).await;
    let refresh = Request::post("/api/v1/auth/refresh")
        .header("content-type", "application/json")
        .header("x-client-type", "native")
        .body(json!({"refresh_token": session["refresh_token"]}).to_string().into())
        .unwrap();
    assert_eq!(send(&app.router, refresh).await.0, 401, "password change revokes sessions");
    assert_eq!(login(&app, "till@example.com", PASSWORD).await.0, 401);
    assert_eq!(login(&app, "till@example.com", "another long password").await.0, 200);
    app.fails("PUT", &path, Some(update(true, json!("short"))), 422, "VALIDATION_FAILED").await;
    app.put(&path, update(false, Value::Null)).await;
    till.fails("GET", "/organization", None, 401, "UNAUTHORIZED").await;

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    let theirs = role_id(&other, "Cashier").await;
    let body =
        json!({"full_name": "T", "phone": null, "role_id": theirs, "territory_id": null, "is_active": true});
    other.fails("PUT", &path, Some(body), 404, "NOT_FOUND").await;
    other.fails("POST", "/users", Some(user("y@example.com", &cashier)), 404, "NOT_FOUND").await;
    assert_eq!(other.get("/users").await["total"], 1);
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn nobody_can_escalate_privileges(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let hr = app
        .post("/roles", json!({"name": "HR", "permissions": ["users.manage", "users.read", "users.read"]}))
        .await;
    assert_eq!(hr["permissions"], json!(["users.manage", "users.read"]));
    app.fails("POST", "/roles", Some(json!({"name": "HR", "permissions": []})), 409, "DUPLICATE").await;
    for bad in ["*", "root"] {
        app.fails(
            "POST",
            "/roles",
            Some(json!({"name": "Bad", "permissions": [bad]})),
            422,
            "VALIDATION_FAILED",
        )
        .await;
    }
    let manager = app.post("/users", user("hr@example.com", &hr["id"])).await;
    let hr_user = signed_in(&app, "hr@example.com").await;

    let owner = role_id(&app, "Owner").await;
    let cashier = role_id(&app, "Cashier").await;
    hr_user.fails("POST", "/users", Some(user("a@example.com", &owner)), 403, "FORBIDDEN").await;
    hr_user.fails("POST", "/users", Some(user("a@example.com", &cashier)), 403, "FORBIDDEN").await;
    hr_user
        .fails("POST", "/roles", Some(json!({"name": "X", "permissions": ["pos.sell"]})), 403, "FORBIDDEN")
        .await;
    let hr_path = format!("/roles/{}", hr["id"].as_str().unwrap());
    let more = json!({"name": "HR", "permissions": ["users.manage", "org.manage"]});
    hr_user.fails("PUT", &hr_path, Some(more.clone()), 403, "FORBIDDEN").await;
    let set = |role: &Value, password: Value| {
        json!({"full_name": "T", "phone": null, "role_id": role, "territory_id": null,
        "is_active": true, "password": password})
    };
    let me = format!("/users/{}", manager["id"].as_str().unwrap());
    hr_user.fails("PUT", &me, Some(set(&owner, Value::Null)), 403, "FORBIDDEN").await;
    // Taking over a stronger account by resetting its password.
    let boss = format!("/users/{}", app.user);
    hr_user.fails("PUT", &boss, Some(set(&hr["id"], json!("a brand new password"))), 403, "FORBIDDEN").await;

    app.put(&hr_path, more).await;
    hr_user.fails("GET", "/users", None, 403, "FORBIDDEN").await;
    let system = format!("/roles/{}", cashier.as_str().unwrap());
    app.fails("PUT", &system, Some(json!({"name": "Cashier", "permissions": []})), 409, "INVALID_STATE")
        .await;
    app.fails(
        "PUT",
        &format!("/roles/{}", Uuid::now_v7()),
        Some(json!({"name": "Z", "permissions": []})),
        404,
        "NOT_FOUND",
    )
    .await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn the_last_owner_stays(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let (owner, cashier) = (role_id(&app, "Owner").await, role_id(&app, "Cashier").await);
    let set = |role: &Value, active: bool| json!({"full_name": "T", "phone": null, "role_id": role, "territory_id": null, "is_active": active});
    let me = format!("/users/{}", app.user);
    app.fails("PUT", &me, Some(set(&owner, false)), 409, "INVALID_STATE").await;
    app.fails("PUT", &me, Some(set(&cashier, true)), 409, "INVALID_STATE").await;
    let second = app.as_role("Owner").await;
    let other = format!("/users/{}", second.user);
    // Both owners try to remove the other one at the same moment.
    let (a, b) = tokio::join!(
        app.call("PUT", &other, None, Some(set(&owner, false))),
        second.call("PUT", &me, None, Some(set(&owner, false)))
    );
    let ok = [a.0, b.0].iter().filter(|s| s.is_success()).count();
    assert_eq!(ok, 1, "{a:?} {b:?}");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn territories_and_audit_log(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let west = app.post("/territories", json!({"name": "West", "parent_id": null})).await;
    app.post("/territories", json!({"name": "Ahmedabad", "parent_id": west["id"]})).await;
    app.fails("POST", "/territories", Some(json!({"name": "West", "parent_id": null})), 409, "DUPLICATE")
        .await;
    app.fails(
        "POST",
        "/territories",
        Some(json!({"name": " ", "parent_id": null})),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    let mr = app.as_role("Medical Representative").await;
    let names: Vec<_> =
        mr.get("/territories").await.as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, ["Ahmedabad", "West"]);
    mr.fails("POST", "/territories", Some(json!({"name": "East", "parent_id": null})), 403, "FORBIDDEN")
        .await;
    mr.fails("GET", "/audit-log", None, 403, "FORBIDDEN").await;

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other
        .fails("POST", "/territories", Some(json!({"name": "N", "parent_id": west["id"]})), 404, "NOT_FOUND")
        .await;
    let log =
        app.get(&format!("/audit-log?entity=territory&entity_id={}", west["id"].as_str().unwrap())).await;
    assert_eq!((log["total"].as_i64(), &log["items"][0]["user_name"]), (Some(1), &json!("Owner")));
    assert_eq!(log["items"][0]["details"]["name"], "West");
    assert_eq!(app.get("/audit-log").await["items"][0]["action"], "territory.created");
    assert_eq!(app.get("/audit-log?per_page=1&page=2").await["items"].as_array().unwrap().len(), 1);
    assert_eq!(other.get("/audit-log").await["total"], 1);
    app.fails("GET", "/audit-log?entity_id=x", None, 422, "VALIDATION_FAILED").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn warehouses(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let body = |code: &str, default: bool, active: bool| json!({"code": code, "name": "Depot", "state_code": "27", "address": null, "is_default": default, "is_active": active});
    let depot = app.post("/warehouses", body("PUN", true, true)).await;
    let all = app.get("/warehouses").await;
    let main = all[1].clone();
    assert_eq!(
        (&all[0]["id"], &main["code"], &main["is_default"]),
        (&depot["id"], &json!("MAIN"), &json!(false))
    );
    app.fails("POST", "/warehouses", Some(body("PUN", false, true)), 409, "DUPLICATE").await;
    app.fails("POST", "/warehouses", Some(body("X", true, false)), 422, "VALIDATION_FAILED").await;
    let path = format!("/warehouses/{}", depot["id"].as_str().unwrap());
    app.fails("PUT", &path, Some(body("PUN", false, true)), 409, "INVALID_STATE").await;
    let main_path = format!("/warehouses/{}", main["id"].as_str().unwrap());
    app.put(&main_path, body("MAIN", true, true)).await;
    assert_eq!(app.put(&path, body("PUN", false, false)).await["is_active"], false);
    let mut own = body("PUN", false, true);
    own["gstin"] = json!(format!(" {} ", common::gstin("27").to_lowercase()));
    assert_eq!(app.put(&path, own.clone()).await["gstin"], common::gstin("27"));
    assert_eq!(app.get("/warehouses").await[1]["gstin"], common::gstin("27"));
    for wrong in [common::gstin("24"), "27AAPFU0939F1ZX".into(), "27".into()] {
        own["gstin"] = json!(wrong);
        let e = app.fails("PUT", &path, Some(own.clone()), 422, "VALIDATION_FAILED").await;
        assert!(e["error"]["fields"]["gstin"].is_string(), "{e}");
    }
    app.as_role("Cashier")
        .await
        .fails("POST", "/warehouses", Some(body("Y", false, true)), 403, "FORBIDDEN")
        .await;
    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("PUT", &path, Some(body("PUN", false, true)), 404, "NOT_FOUND").await;
}

/// Every A03 route, so a missing registration or a clashing operation id is noticed.
#[test]
fn openapi_operations_are_unique() {
    let api = serde_json::to_value(businessos_server::openapi()).unwrap();
    let mut ids = std::collections::HashSet::new();
    for (path, item) in api["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            if let Some(id) = op["operationId"].as_str() {
                assert!(ids.insert(id.to_owned()), "{method} {path}: duplicate operation id {id}");
            }
        }
    }
    for (path, methods) in [
        ("/organization", &["get", "put"][..]),
        ("/users", &["get", "post"]),
        ("/users/{id}", &["put"]),
        ("/roles", &["get", "post"]),
        ("/roles/{id}", &["put"]),
        ("/territories", &["get", "post"]),
        ("/audit-log", &["get"]),
        ("/categories", &["get", "post"]),
        ("/categories/{id}", &["put"]),
        ("/products", &["get", "post"]),
        ("/products/{id}", &["get", "put"]),
        ("/catalog", &["get"]),
        ("/price-lists", &["get", "post"]),
        ("/price-lists/{id}", &["put"]),
        ("/price-lists/{id}/items", &["get", "put"]),
        ("/customers", &["get", "post"]),
        ("/customers/{id}", &["get", "put"]),
        ("/customers/{id}/ledger", &["get"]),
        ("/suppliers", &["get", "post"]),
        ("/suppliers/{id}", &["get", "put"]),
        ("/suppliers/{id}/ledger", &["get"]),
        ("/warehouses", &["get", "post"]),
        ("/warehouses/{id}", &["put"]),
        ("/stock", &["get"]),
        ("/stock/movements", &["get"]),
        ("/stock/adjustments", &["post"]),
        ("/stock/transfers", &["post"]),
        ("/purchase-orders", &["get", "post"]),
        ("/purchase-orders/{id}", &["get"]),
        ("/purchase-orders/{id}/cancel", &["post"]),
        ("/goods-receipts", &["get", "post"]),
        ("/accounting/trial-balance", &["get"]),
        ("/reports/dashboard", &["get"]),
        ("/reports/gst-summary", &["get"]),
        ("/reports/receivables-aging", &["get"]),
    ] {
        for m in methods {
            assert!(api["paths"][format!("/api/v1{path}")][m].is_object(), "{m} {path} is missing");
        }
    }
}
