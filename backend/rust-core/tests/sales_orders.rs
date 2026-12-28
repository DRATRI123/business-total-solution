mod common;
mod sales_support;
use common::TestApp;
use rust_decimal::dec;
use sales_support::{Shop, d, id, line, order};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn full_lifecycle_intra_state_with_batches(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "12", "100", false).await;
    let b = shop.product("Balm", "18", "118", true).await;
    shop.stock(a, Some(("LATE", "2091-01-01")), "20", "50").await;
    shop.stock(a, Some(("SOON", "2090-01-01")), "4", "40").await;
    shop.stock(a, Some(("GONE", "2020-01-01")), "100", "1").await;
    shop.stock(b, None, "5", "70").await;
    let customer = shop.customer("Medico", "24", Some("5000"), 30).await;
    let items = vec![json!({"variant_id": a, "quantity": "10", "discount_percent": "10"}), line(b, "1")];

    let quote = app.post("/orders/quote", order(customer, items.clone())).await;
    assert_eq!(d(&quote["totals"]["grand_total"]), dec!(1126));
    assert_eq!(d(&quote["lines"][0]["available"]), dec!(24));
    assert_eq!(d(&quote["credit_available"]), dec!(5000));
    assert_eq!(quote["lines"][0]["price_source"], "base");
    assert_eq!(shop.count("SELECT count(*) FROM sales_orders").await, 0);

    let o = shop.order(customer, items).await;
    let oid = id(&o["id"]);
    assert_eq!(o["status"], "pending_approval");
    assert_eq!(o["place_of_supply"], "24");
    assert!(o["order_no"].as_str().unwrap().starts_with("ORD/"));
    for (field, want) in [
        ("subtotal", dec!(1118)),
        ("discount_total", dec!(100)),
        ("taxable_total", dec!(1000)),
        ("cgst_total", dec!(63)),
        ("sgst_total", dec!(63)),
        ("igst_total", dec!(0)),
        ("round_off", dec!(0)),
        ("grand_total", dec!(1126)),
    ] {
        assert_eq!(d(&o["totals"][field]), want, "{field}");
    }
    assert_eq!(shop.on_hand(a).await.1, dec!(0));

    let o = app.post(&format!("/orders/{oid}/approve"), json!({})).await;
    assert_eq!(o["status"], "approved");
    assert!(o["approved_at"].is_string());
    assert_eq!(shop.on_hand(a).await, (dec!(124), dec!(10)));
    let quote = app.post("/orders/quote", order(customer, vec![line(a, "1")])).await;
    assert_eq!(d(&quote["credit_available"]), dec!(3874));
    assert_eq!(d(&quote["lines"][0]["available"]), dec!(14));

    let key = "invoice-key-1";
    let path = format!("/orders/{oid}/invoice");
    let (status, inv) = app.call("POST", &path, Some(key), None).await;
    assert_eq!(status, 201, "{inv}");
    let (status, again) = app.call("POST", &path, Some(key), None).await;
    assert_eq!((status.as_u16(), &again["id"]), (201, &inv["id"]));
    app.fails("POST", &path, None, 409, "INVALID_STATE").await;
    let lines: Vec<_> = inv["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["batch_no"].as_str(),
                d(&l["quantity"]),
                d(&l["discount"]),
                d(&l["taxable"]),
                d(&l["cgst"]),
                d(&l["line_total"]),
            )
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            (Some("SOON"), dec!(4), dec!(40), dec!(360), dec!(21.60), dec!(403.20)),
            (Some("LATE"), dec!(6), dec!(60), dec!(540), dec!(32.40), dec!(604.80)),
            (None, dec!(1), dec!(0), dec!(100), dec!(9), dec!(118)),
        ]
    );
    assert_eq!(d(&inv["totals"]["grand_total"]), dec!(1126));
    assert_eq!((inv["payment_status"].as_str(), d(&inv["amount_due"])), (Some("unpaid"), dec!(1126)));
    assert_eq!(
        (inv["buyer"]["name"].as_str(), inv["seller"]["name"].as_str()),
        (Some("Medico"), Some("Test Pharma"))
    );
    let days: chrono::NaiveDate = inv["due_date"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        (days - inv["invoice_date"].as_str().unwrap().parse::<chrono::NaiveDate>().unwrap()).num_days(),
        30
    );
    assert_eq!(shop.on_hand(a).await, (dec!(114), dec!(0)));
    for (account, want) in [
        ("1100", dec!(1126)),
        ("4000", dec!(-1000)),
        ("2100", dec!(-63)),
        ("2101", dec!(-63)),
        ("2102", dec!(0)),
        ("5000", dec!(530)),
        ("1200", dec!(1610) - dec!(530)),
    ] {
        assert_eq!(shop.balance(account, None).await, want, "{account}");
    }

    let o =
        app.post(&format!("/orders/{oid}/dispatch"), json!({"carrier": "DTDC", "tracking_no": " T1 "})).await;
    assert_eq!(
        (o["status"].as_str(), o["shipment"]["tracking_no"].as_str()),
        (Some("dispatched"), Some("T1"))
    );
    let o = app.post(&format!("/orders/{oid}/deliver"), json!({})).await;
    assert_eq!((o["status"].as_str(), o["shipment"]["delivered_at"].is_string()), (Some("delivered"), true));
    assert_eq!(o["invoice_no"], inv["invoice_no"]);

    let list = app.get("/orders?status=delivered&channel=wholesale&q=medic&per_page=1").await;
    assert_eq!((list["total"].as_i64(), id(&list["items"][0]["id"])), (Some(1), oid));
    let today = inv["invoice_date"].as_str().unwrap();
    assert_eq!(app.get(&format!("/orders?from={today}&to={today}")).await["total"], 1);
    assert_eq!(app.get("/orders?to=2020-01-01").await["total"], 0);
    assert_eq!(app.get("/orders?page=9").await["total"], 1);
    assert_eq!(
        app.get(&format!("/invoices?customer_id={customer}&payment_status=unpaid&from={today}")).await["total"],
        1
    );
    assert_eq!(app.get("/invoices?payment_status=paid").await["total"], 0);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn inter_state_tax_and_round_off(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Syrup", "5", "33.33", false).await;
    let b = shop.product("Soap", "18", "99.99", true).await;
    shop.stock(a, None, "10", "10").await;
    shop.stock(b, None, "10", "10").await;
    let customer = shop.customer("Mumbai Chemist", "27", None, 0).await;
    let inv = shop.invoiced(customer, vec![line(a, "3"), line(b, "1")]).await;
    // 99.99 + 5% = 104.99; 99.99 incl. 18% = 84.74 + 15.25
    let t = &inv["totals"];
    assert_eq!(inv["place_of_supply"], "27");
    assert_eq!(
        (d(&t["taxable_total"]), d(&t["igst_total"]), d(&t["cgst_total"])),
        (dec!(184.73), dec!(20.25), dec!(0))
    );
    assert_eq!((d(&t["round_off"]), d(&t["grand_total"])), (dec!(0.02), dec!(205)));
    assert_eq!(shop.balance("2102", None).await, dec!(-20.25));
    assert_eq!(shop.balance("4900", None).await, dec!(-0.02));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn illegal_transitions_are_refused(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "12", "100", false).await;
    shop.stock(a, None, "100", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let ship = json!({"carrier": "Own van"});
    let reason = json!({"reason": "mistake"});
    let oid = id(&shop.order(c, vec![line(a, "1")]).await["id"]);
    let act = |name: &str| format!("/orders/{oid}/{name}");
    let refuse = async |actions: &[&str]| {
        for &name in actions {
            let body = match name {
                "dispatch" => &ship,
                "cancel" => &reason,
                _ => &json!({}),
            };
            app.fails("POST", &act(name), Some(body.clone()), 409, "INVALID_STATE").await;
        }
    };
    refuse(&["invoice", "dispatch", "deliver"]).await;
    app.post(&act("approve"), json!({})).await;
    refuse(&["approve", "dispatch", "deliver"]).await;
    app.post(&act("invoice"), json!({})).await;
    refuse(&["approve", "invoice", "deliver", "cancel"]).await;
    app.post(&act("dispatch"), ship.clone()).await;
    refuse(&["approve", "invoice", "dispatch", "cancel"]).await;
    app.post(&act("deliver"), json!({})).await;
    refuse(&["approve", "invoice", "dispatch", "deliver", "cancel"]).await;

    let oid = id(&shop.order(c, vec![line(a, "1")]).await["id"]);
    app.post(&format!("/orders/{oid}/cancel"), reason.clone()).await;
    for name in ["approve", "invoice", "dispatch", "deliver", "cancel"] {
        let body = match name {
            "dispatch" => &ship,
            "cancel" => &reason,
            _ => &json!({}),
        };
        app.fails("POST", &format!("/orders/{oid}/{name}"), Some(body.clone()), 409, "INVALID_STATE").await;
    }
    let ghost = Uuid::now_v7();
    app.fails("POST", &format!("/orders/{ghost}/approve"), Some(json!({})), 404, "NOT_FOUND").await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn credit_limit_holds_under_concurrent_approval(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "1000", "50").await;
    let c = shop.customer("Medico", "24", Some("1000"), 0).await;
    let approve = |id: Uuid| format!("/orders/{id}/approve");
    let first = id(&shop.order(c, vec![line(a, "6")]).await["id"]);
    let second = id(&shop.order(c, vec![line(a, "6")]).await["id"]);
    let (p1, p2) = (approve(first), approve(second));
    let (x, y) = tokio::join!(
        app.call("POST", &p1, None, Some(json!({}))),
        app.call("POST", &p2, None, Some(json!({}))),
    );
    let mut codes = [x.0.as_u16(), y.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409], "{x:?} {y:?}");
    let (won, lost) = if x.0 == 200 { (first, second) } else { (second, first) };
    app.post(&format!("/orders/{won}/invoice"), json!({})).await;
    app.fails("POST", &approve(lost), Some(json!({})), 409, "CREDIT_LIMIT_EXCEEDED").await;
    let exact = id(&shop.order(c, vec![line(a, "4")]).await["id"]);
    app.post(&approve(exact), json!({})).await;

    let manager = app.as_role("Sales Manager").await;
    manager.fails("POST", &approve(lost), Some(json!({"override_credit": true})), 403, "FORBIDDEN").await;
    app.post(&approve(lost), json!({"override_credit": true})).await;

    let blocked = shop.customer("Blocked", "24", None, 0).await;
    let o = id(&shop.order(blocked, vec![line(a, "1")]).await["id"]);
    shop.sql("UPDATE parties SET status = 'blocked' WHERE id = $1", blocked).await;
    app.fails("POST", &approve(o), Some(json!({"override_credit": true})), 409, "CUSTOMER_NOT_APPROVED")
        .await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stock_is_reserved_and_released(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "10", false).await;
    let b = shop.product("Balm", "0", "10", false).await;
    shop.stock(a, None, "10", "5").await;
    shop.stock(b, None, "10", "5").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    // Two lines of one variant compete for the same stock, and a failure reserves nothing.
    let o = id(&shop.order(c, vec![line(b, "1"), line(a, "6"), line(a, "5")]).await["id"]);
    let e =
        app.fails("POST", &format!("/orders/{o}/approve"), Some(json!({})), 409, "INSUFFICIENT_STOCK").await;
    assert!(e["error"]["message"].as_str().unwrap().contains("Tonic: short by 1"), "{e}");
    assert_eq!(shop.on_hand(b).await, (dec!(10), dec!(0)));

    let o1 = shop.approved(c, vec![line(a, "4"), line(a, "3")]).await;
    let o2 = id(&shop.order(c, vec![line(a, "4")]).await["id"]);
    app.fails("POST", &format!("/orders/{o2}/approve"), Some(json!({})), 409, "INSUFFICIENT_STOCK").await;
    let o = app.post(&format!("/orders/{o1}/cancel"), json!({"reason": " wrong pack "})).await;
    assert_eq!((o["status"].as_str(), o["cancel_reason"].as_str()), (Some("cancelled"), Some("wrong pack")));
    assert_eq!(shop.on_hand(a).await, (dec!(10), dec!(0)));
    app.post(&format!("/orders/{o2}/approve"), json!({})).await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;

    let inv = shop.invoiced(c, vec![line(a, "2"), line(a, "3")]).await;
    let q: Vec<_> = inv["items"].as_array().unwrap().iter().map(|l| d(&l["quantity"])).collect();
    assert_eq!(q, [dec!(2), dec!(3)]);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_batch_that_expired_after_approval_is_not_invoiced(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Tonic", "0", "10", false).await;
    shop.stock(a, Some(("OLD", "2090-01-01")), "5", "5").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let o = shop.approved(c, vec![line(a, "5")]).await;
    shop.sql("UPDATE batches SET expiry_date = '2020-01-01' WHERE variant_id = $1", a).await;
    let path = format!("/orders/{o}/invoice");
    shop.app.fails("POST", &path, None, 409, "INSUFFICIENT_STOCK").await;
    assert_eq!(shop.on_hand(a).await, (dec!(5), dec!(5)));
    shop.stock(a, Some(("NEW", "2090-01-01")), "5", "6").await;
    let inv = shop.app.post(&path, json!({})).await;
    assert_eq!(inv["items"][0]["batch_no"], "NEW");
    assert_eq!(shop.on_hand(a).await, (dec!(5), dec!(0)));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn price_lists_overrides_and_input_checks(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let mut tx = shop.tx().await;
    let (own, chan) = (Uuid::now_v7(), Uuid::now_v7());
    for (list, name, channel) in [(own, "Own", None), (chan, "Wholesale", Some("wholesale"))] {
        sqlx::query("INSERT INTO price_lists (id, organization_id, name, channel, prices_include_tax) VALUES ($1,$2,$3,$4,true)")
            .bind(list).bind(app.org).bind(name).bind(channel).execute(&mut *tx).await.unwrap();
    }
    for (list, min, price) in [(own, 10, 80), (own, 50, 70), (chan, 1, 90)] {
        sqlx::query("INSERT INTO price_list_items (id, organization_id, price_list_id, variant_id, min_qty, price) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(Uuid::now_v7()).bind(app.org).bind(list).bind(a).bind(min).bind(price).execute(&mut *tx).await.unwrap();
    }
    sqlx::query("UPDATE parties SET price_list_id = $1 WHERE id = $2")
        .bind(own)
        .bind(c)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let price = async |qty: &str| {
        let q = app.post("/orders/quote", order(c, vec![line(a, qty)])).await;
        (d(&q["lines"][0]["unit_price"]), q["lines"][0]["price_source"].as_str().unwrap().to_owned())
    };
    assert_eq!(price("5").await, (dec!(90), "channel_list".into()));
    assert_eq!(price("10").await, (dec!(80), "customer_list".into()));
    assert_eq!(price("50").await, (dec!(70), "customer_list".into()));
    shop.sql("UPDATE price_lists SET is_active = false WHERE id = $1", own).await;
    assert_eq!(price("50").await, (dec!(90), "channel_list".into()));

    let mr = app.as_role("Medical Representative").await;
    let with = |extra: serde_json::Value| {
        let mut l = line(a, "1");
        l.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        Some(order(c, vec![l]))
    };
    mr.post("/orders", with(json!({"unit_price": "90.00", "price_includes_tax": true})).unwrap()).await;
    mr.fails("POST", "/orders", with(json!({"unit_price": "89"})), 403, "FORBIDDEN").await;
    mr.fails(
        "POST",
        "/orders",
        with(json!({"unit_price": "90", "price_includes_tax": false})),
        403,
        "FORBIDDEN",
    )
    .await;
    mr.fails("POST", "/orders", with(json!({"discount_percent": "1"})), 403, "FORBIDDEN").await;
    app.post("/orders", with(json!({"unit_price": "89", "discount_percent": "1"})).unwrap()).await;

    let bad = async |body| app.fails("POST", "/orders", Some(body), 422, "VALIDATION_FAILED").await;
    bad(order(c, vec![])).await;
    bad(order(c, vec![line(a, "1"); 501])).await;
    bad(order(c, vec![line(a, "0")])).await;
    bad(order(c, vec![line(a, "1.0001")])).await;
    bad(order(c, vec![line(Uuid::now_v7(), "1")])).await;
    bad(with(json!({"discount_percent": "100.5"})).unwrap()).await;
    bad(with(json!({"discount_percent": "1.23456"})).unwrap()).await;
    bad(json!({"channel": "pos", "customer_id": c, "items": [line(a, "1")]})).await;
    bad(json!({"channel": "retail", "customer_id": c, "ordered_at": "1999-01-01T00:00:00Z", "items": [line(a, "1")]})).await;
    app.fails("POST", "/orders", Some(order(Uuid::now_v7(), vec![line(a, "1")])), 404, "NOT_FOUND").await;
    let pending = id(&shop.order(c, vec![line(a, "1")]).await["id"]);
    shop.sql("UPDATE product_variants SET is_active = false WHERE id = $1", a).await;
    bad(order(c, vec![line(a, "1")])).await;
    app.fails("POST", &format!("/orders/{pending}/approve"), Some(json!({})), 409, "INVALID_STATE").await;
    shop.sql("UPDATE product_variants SET is_active = true WHERE id = $1", a).await;
    shop.sql("UPDATE warehouses SET is_active = false WHERE id = $1", shop.warehouse).await;
    bad(order(c, vec![line(a, "1")])).await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn creation_is_idempotent(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let oid = Uuid::now_v7();
    let mut body = order(c, vec![line(a, "1")]);
    body["id"] = json!(oid);
    body["external_ref"] = json!("AMZ-1");
    let (x, y) = tokio::join!(
        app.call("POST", "/orders", None, Some(body.clone())),
        app.call("POST", "/orders", None, Some(body.clone())),
    );
    assert_eq!((x.0.as_u16(), y.0.as_u16()), (201, 201));
    assert_eq!(x.1, y.1);
    assert_eq!(shop.count("SELECT count(*) FROM sales_orders").await, 1);
    let mut changed = body.clone();
    changed["items"][0]["quantity"] = json!("2");
    app.fails("POST", "/orders", Some(changed), 409, "IDEMPOTENCY_MISMATCH").await;
    body["id"] = json!(Uuid::now_v7());
    app.fails("POST", "/orders", Some(body), 409, "DUPLICATE").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn permissions_visibility_and_tenants(pool: PgPool) {
    let shop = Shop::new(pool.clone()).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "10", "5").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let mr = app.as_role("Medical Representative").await;
    let mr2 = app.as_role("Medical Representative").await;
    let mine = mr.post("/orders", order(c, vec![line(a, "1")])).await;
    let mine = id(&mine["id"]);
    let owners = id(&shop.order(c, vec![line(a, "1")]).await["id"]);

    assert_eq!(mr.get("/orders").await["total"], 1);
    assert_eq!(mr2.get("/orders").await["total"], 0);
    assert_eq!(app.get("/orders").await["total"], 2);
    mr.get(&format!("/orders/{mine}")).await;
    let reason = Some(json!({"reason": "x"}));
    for (method, path, body) in
        [("GET", format!("/orders/{mine}"), None), ("POST", format!("/orders/{mine}/cancel"), reason.clone())]
    {
        mr2.fails(method, &path, body, 404, "NOT_FOUND").await;
    }
    mr.fails("POST", &format!("/orders/{mine}/approve"), Some(json!({})), 403, "FORBIDDEN").await;
    mr.fails("POST", &format!("/orders/{mine}/invoice"), None, 403, "FORBIDDEN").await;
    mr.fails("POST", &format!("/orders/{mine}/deliver"), None, 403, "FORBIDDEN").await;
    mr.fails("POST", &format!("/orders/{owners}/cancel"), reason.clone(), 404, "NOT_FOUND").await;
    mr.fails("GET", "/invoices", None, 403, "FORBIDDEN").await;
    app.post(&format!("/orders/{mine}/approve"), json!({})).await;
    mr.fails("POST", &format!("/orders/{mine}/cancel"), reason.clone(), 403, "FORBIDDEN").await;
    let own2 = id(&mr.post("/orders", order(c, vec![line(a, "1")])).await["id"]);
    mr.post(&format!("/orders/{own2}/cancel"), json!({"reason": "typo"})).await;
    let cashier = app.as_role("Cashier").await;
    cashier.fails("GET", "/orders", None, 403, "FORBIDDEN").await;
    cashier.fails("POST", "/orders", Some(order(c, vec![line(a, "1")])), 403, "FORBIDDEN").await;
    let warehouse = app.as_role("Warehouse").await;
    warehouse.fails("POST", "/orders/quote", Some(order(c, vec![line(a, "1")])), 403, "FORBIDDEN").await;

    let inv = id(&app.post(&format!("/orders/{mine}/invoice"), json!({})).await["id"]);
    let other = Shop::over(TestApp::register(app.router.clone(), pool, "rival@example.com").await).await;
    let theirs = other.customer("Rival customer", "24", None, 0).await;
    let rival = &other.app;
    rival.fails("GET", &format!("/orders/{mine}"), None, 404, "NOT_FOUND").await;
    rival.fails("GET", &format!("/invoices/{inv}"), None, 404, "NOT_FOUND").await;
    rival.fails("POST", &format!("/orders/{owners}/approve"), Some(json!({})), 404, "NOT_FOUND").await;
    rival.fails("POST", "/orders", Some(order(c, vec![line(a, "1")])), 404, "NOT_FOUND").await;
    rival.fails("POST", "/orders", Some(order(theirs, vec![line(a, "1")])), 422, "VALIDATION_FAILED").await;
    let ret = json!({"reason": "x", "items": [{"invoice_item_id": inv, "quantity": "1", "restock": true}]});
    rival.fails("POST", &format!("/invoices/{inv}/returns"), Some(ret), 404, "NOT_FOUND").await;
    let pay = json!({"direction": "in", "party_id": c, "method": "cash", "amount": "1"});
    rival.fails("POST", "/payments", Some(pay), 404, "NOT_FOUND").await;
    assert_eq!(rival.get("/orders").await["total"], 0);
    assert_eq!(rival.get("/invoices").await["total"], 0);
}
