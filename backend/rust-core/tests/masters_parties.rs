mod common;
use common::TestApp;
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;

fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("not a decimal string: {v}")).parse().unwrap()
}
fn customer(name: &str, kind: &str) -> Value {
    json!({"code": null, "name": name, "customer_type": kind, "contact_person": null, "phone": null, "email": null,
        "gstin": null, "drug_license_no": null, "state_code": "24", "billing_address": null, "shipping_address": null,
        "credit_limit": null, "credit_days": 0, "price_list_id": null, "territory_id": null, "status": null,
        "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": true, "version": null})
}
fn supplier(name: &str) -> Value {
    json!({"code": null, "name": name, "contact_person": null, "phone": null, "email": null, "gstin": null,
        "state_code": "27", "billing_address": null, "credit_days": 30, "status": null, "version": null})
}
fn with(mut v: Value, changes: &[(&str, Value)]) -> Value {
    for (k, x) in changes {
        v[*k] = x.clone();
    }
    v
}
fn path(kind: &str, v: &Value) -> String {
    format!("/{kind}/{}", v["id"].as_str().unwrap())
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn customer_lifecycle(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    app.post("/customers", with(customer("Typed", "retailer"), &[("code", json!("C00002"))])).await;
    let a = app
        .post(
            "/customers",
            with(
                customer("Apex", "distributor"),
                &[("credit_limit", json!("5000")), ("credit_days", json!(30))],
            ),
        )
        .await;
    assert_eq!(
        (&a["code"], &a["status"], d(&a["credit_limit"])),
        (&json!("C00001"), &json!("approved"), dec!(5000))
    );
    assert_eq!(d(&a["outstanding"]), dec!(0));
    let b = app.post("/customers", customer("Bio", "retailer")).await;
    assert_eq!(
        (&b["code"], &b["credit_limit"]),
        (&json!("C00003"), &Value::Null),
        "skips codes typed by hand"
    );
    app.fails(
        "POST",
        "/customers",
        Some(with(customer("X", "retailer"), &[("code", json!("C00001"))])),
        409,
        "DUPLICATE",
    )
    .await;
    let bad = with(
        customer("X", "retailer"),
        &[("gstin", json!("27AAPFU0939F1ZV")), ("credit_days", json!(400)), ("email", json!("x"))],
    );
    let e = app.fails("POST", "/customers", Some(bad), 422, "VALIDATION_FAILED").await;
    for f in ["gstin", "credit_days", "email"] {
        assert!(e["error"]["fields"][f].is_string(), "{f}");
    }
    app.fails("POST", "/customers", Some(customer("X", "alien")), 422, "VALIDATION_FAILED").await;

    let edit = with(
        customer("Apex Ltd", "distributor"),
        &[
            ("version", json!(1)),
            ("status", json!("blocked")),
            ("gstin", json!("27aapfu0939f1zv")),
            ("state_code", json!("27")),
        ],
    );
    let a2 = app.put(&path("customers", &a), edit.clone()).await;
    assert_eq!(
        (&a2["code"], &a2["version"], &a2["gstin"]),
        (&json!("C00001"), &json!(2), &json!("27AAPFU0939F1ZV"))
    );
    app.fails("PUT", &path("customers", &a), Some(edit), 409, "VERSION_CONFLICT").await;
    assert_eq!(app.get("/customers?status=blocked").await["total"], 1);
    assert_eq!(app.get("/customers?customer_type=retailer&q=bio").await["items"][0]["id"], b["id"]);
    assert_eq!(app.get("/customers?per_page=2").await["total"], 4);
    app.fails("GET", "/customers?status=odd", None, 422, "VALIDATION_FAILED").await;

    let s = app.post("/suppliers", supplier("Sup")).await;
    app.fails("GET", &format!("/customers/{}", s["id"].as_str().unwrap()), None, 404, "NOT_FOUND").await;
    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("GET", &path("customers", &a), None, 404, "NOT_FOUND").await;
    other.fails("GET", &format!("{}/ledger", path("customers", &a)), None, 404, "NOT_FOUND").await;
    other
        .fails(
            "PUT",
            &path("customers", &a),
            Some(with(customer("H", "dealer"), &[("version", json!(2))])),
            404,
            "NOT_FOUND",
        )
        .await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn credit_terms_need_permission(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let list = app
        .post(
            "/price-lists",
            json!({"name": "L", "channel": null, "prices_include_tax": false, "is_active": true}),
        )
        .await;
    let mr = app.as_role("Medical Representative").await;
    let greedy = [
        ("credit_limit", json!("99999")),
        ("credit_days", json!(90)),
        ("price_list_id", list["id"].clone()),
        ("status", json!("approved")),
    ];
    let dist = mr.post("/customers", with(customer("Dist", "distributor"), &greedy)).await;
    assert_eq!(
        (&dist["status"], d(&dist["credit_limit"]), &dist["credit_days"], &dist["price_list_id"]),
        (&json!("pending"), dec!(0), &json!(0), &Value::Null)
    );
    let shop = mr.post("/customers", customer("Shop", "retailer")).await;
    assert_eq!((&shop["status"], d(&shop["credit_limit"])), (&json!("approved"), dec!(0)));

    let p = path("customers", &shop);
    let same = with(
        customer("Shop 2", "retailer"),
        &[("credit_limit", json!("0.00")), ("version", json!(1)), ("status", json!("approved"))],
    );
    assert_eq!(mr.put(&p, same.clone()).await["name"], "Shop 2");
    let same = with(same, &[("version", json!(2))]);
    for change in greedy.iter().take(3).cloned().chain([("status", json!("blocked"))]) {
        mr.fails("PUT", &p, Some(with(same.clone(), &[change])), 403, "FORBIDDEN").await;
    }
    let promoted =
        mr.put(&p, with(same.clone(), &[("customer_type", json!("dealer")), ("status", Value::Null)])).await;
    assert_eq!(promoted["status"], "pending", "a dealer needs approval however it came to be one");
    let ok = app
        .put(
            &p,
            with(
                same,
                &[("version", json!(3)), ("status", json!("approved")), ("credit_limit", json!("1000"))],
            ),
        )
        .await;
    assert_eq!((&ok["status"], d(&ok["credit_limit"])), (&json!("approved"), dec!(1000)));
    app.as_role("Cashier")
        .await
        .fails("POST", "/customers", Some(customer("Q", "retailer")), 403, "FORBIDDEN")
        .await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn walk_in_customer_is_protected(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let w = app.get("/customers?q=WALKIN").await["items"][0].clone();
    let body =
        with(customer("Counter sale", "consumer"), &[("version", json!(1)), ("credit_limit", json!("0"))]);
    for bad in [
        ("code", json!("OTHER")),
        ("status", json!("blocked")),
        ("credit_limit", json!("10")),
        ("credit_limit", Value::Null),
    ] {
        app.fails("PUT", &path("customers", &w), Some(with(body.clone(), &[bad])), 409, "INVALID_STATE")
            .await;
    }
    assert_eq!(app.put(&path("customers", &w), body).await["code"], "WALKIN");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn suppliers_and_ledger(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let s = app.post("/suppliers", supplier("Himalaya")).await;
    assert_eq!((&s["code"], &s["status"]), (&json!("S00001"), &json!("approved")));
    let s2 = app
        .put(
            &path("suppliers", &s),
            with(supplier("Himalaya Drug"), &[("version", json!(1)), ("code", json!("HIM"))]),
        )
        .await;
    assert_eq!((&s2["code"], &s2["version"]), (&json!("HIM"), &json!(2)));
    app.fails(
        "PUT",
        &path("suppliers", &s),
        Some(with(supplier("H"), &[("version", json!(1))])),
        409,
        "VERSION_CONFLICT",
    )
    .await;
    assert_eq!(app.get("/suppliers?q=him").await["total"], 1);

    // Three entries on different days, straight into the journal.
    let mut tx = businessos_server::db::Db::new(pool.clone()).tenant(app.org).await.unwrap();
    for (day, narration, payable) in [
        ("2026-04-01", "bill 1", "100.00"),
        ("2026-04-10", "bill 2", "50.00"),
        ("2026-04-20", "paid", "-120.00"),
    ] {
        let entry = uuid::Uuid::now_v7();
        sqlx::query("INSERT INTO journal_entries (id, organization_id, entry_date, ref_type, ref_id, narration) VALUES ($1,$2,$3::date,'test',$1,$4)")
            .bind(entry).bind(app.org).bind(day).bind(narration).execute(&mut *tx).await.unwrap();
        for (code, party, sign) in [("2000", Some(s["id"].as_str().unwrap()), "1"), ("1010", None, "-1")] {
            sqlx::query("INSERT INTO journal_lines (id, organization_id, entry_id, account_id, party_id, debit, credit)
                SELECT gen_random_uuid(), $1, $2, id, $4::uuid, greatest(-$5::numeric*$6::numeric,0), greatest($5::numeric*$6::numeric,0) FROM accounts WHERE code=$3")
                .bind(app.org).bind(entry).bind(code).bind(party).bind(payable).bind(sign).execute(&mut *tx).await.unwrap();
        }
    }
    tx.commit().await.unwrap();
    let base = format!("{}/ledger", path("suppliers", &s));
    let l = app.get(&base).await;
    assert_eq!(
        (l["lines"].as_array().unwrap().len(), d(&l["opening_balance"]), d(&l["closing_balance"])),
        (3, dec!(0), dec!(30))
    );
    let l = app.get(&format!("{base}?from=2026-04-05&to=2026-04-20")).await;
    let balances: Vec<_> = l["lines"].as_array().unwrap().iter().map(|x| d(&x["balance"])).collect();
    assert_eq!((d(&l["opening_balance"]), balances), (dec!(100), vec![dec!(150), dec!(30)]));
    assert_eq!(d(&app.get(&path("suppliers", &s)).await["outstanding"]), dec!(30));
    assert_eq!(d(&app.get("/suppliers").await["items"][0]["outstanding"]), dec!(30));
    app.fails("GET", &format!("{base}?from=2026-05-01&to=2026-04-01"), None, 422, "VALIDATION_FAILED").await;
    app.fails("GET", &format!("/customers/{}/ledger", s["id"].as_str().unwrap()), None, 404, "NOT_FOUND")
        .await;
    app.as_role("Warehouse").await.fails("GET", &base, None, 403, "FORBIDDEN").await;
    let tb = app.get("/accounting/trial-balance?as_of=2026-04-10").await;
    assert_eq!((d(&tb["total_debit"]), d(&tb["total_credit"])), (dec!(150), dec!(150)));
    app.as_role("Warehouse").await.fails("GET", "/accounting/trial-balance", None, 403, "FORBIDDEN").await;
    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("GET", &path("suppliers", &s), None, 404, "NOT_FOUND").await;
}
