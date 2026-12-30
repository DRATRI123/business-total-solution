mod common;
use common::TestApp;
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("not a decimal string: {v}")).parse().unwrap()
}

struct Fx {
    app: TestApp,
    main: Value,
    depot: Value,
    supplier: Value,
    /// Not batch-tracked, 12 % GST, cost 40, reorder level 10.
    plain: Value,
    /// Batch-tracked, 5 % GST.
    tracked: Value,
}

async fn product(app: &TestApp, sku: &str, gst: &str, track: bool, reorder: &str) -> Value {
    let p = app.post("/products", json!({"category_id": null, "name": sku, "brand": null, "description": null, "hsn_code": null,
        "gst_rate": gst, "unit": "pcs", "track_batches": track, "is_active": true, "version": null, "variants": [
          {"id": null, "sku": sku, "barcode": null, "name": "", "mrp": null, "sale_price": "100", "sale_price_includes_tax": false,
           "purchase_price": "40", "reorder_level": reorder, "is_active": true}]})).await;
    p["variants"][0]["id"].clone()
}

async fn supplier(app: &TestApp, state: &str) -> Value {
    app.post("/suppliers", json!({"code": null, "name": format!("Supplier {state}"), "contact_person": null, "phone": null, "email": null,
        "gstin": common::gstin(state), "state_code": state, "billing_address": null, "credit_days": 0, "status": null, "version": null})).await["id"].clone()
}

async fn fixture(pool: PgPool) -> Fx {
    let app = TestApp::new(pool).await;
    let main = app.get("/warehouses").await[0]["id"].clone();
    let depot = app.post("/warehouses", json!({"code": "DEP", "name": "Depot", "state_code": "24", "address": null, "is_default": false, "is_active": true})).await["id"].clone();
    let supplier = supplier(&app, "24").await;
    let plain = product(&app, "PLAIN", "12", false, "10").await;
    let tracked = product(&app, "TRACKED", "5", true, "0").await;
    Fx { app, main, depot, supplier, plain, tracked }
}

impl Fx {
    async fn on_hand(&self, warehouse: &Value, variant: &Value) -> Decimal {
        let v = self
            .app
            .get(&format!(
                "/stock?warehouse_id={}&variant_id={}",
                warehouse.as_str().unwrap(),
                variant.as_str().unwrap()
            ))
            .await;
        v["items"].as_array().unwrap().iter().map(|r| d(&r["on_hand"])).sum()
    }
    async fn account(&self, code: &str) -> Decimal {
        let tb = self.app.get("/accounting/trial-balance").await;
        assert_eq!(tb["total_debit"], tb["total_credit"]);
        let r = tb["rows"].as_array().unwrap().iter().find(|r| r["code"] == code).unwrap().clone();
        d(&r["debit"]) - d(&r["credit"])
    }
    fn adjust(&self, opening: bool, lines: Vec<Value>) -> Value {
        json!({"warehouse_id": self.main, "opening": opening, "reason": "count", "lines": lines})
    }
    fn plain_line(&self, q: &str) -> Value {
        json!({"variant_id": self.plain, "quantity": q})
    }
    fn receipt(&self, bill: &str, po: Value, items: Vec<Value>) -> Value {
        json!({"purchase_order_id": po, "supplier_id": self.supplier, "warehouse_id": self.main, "supplier_invoice_no": bill,
            "supplier_invoice_date": "2026-04-01", "items": items})
    }
    async fn order(&self, items: Value) -> Value {
        self.app
            .post(
                "/purchase-orders",
                json!({"supplier_id": self.supplier, "warehouse_id": self.main, "expected_date": null,
            "notes": null, "items": items}),
            )
            .await
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn opening_stock_and_adjustments_post_to_the_ledger(pool: PgPool) {
    let f = fixture(pool.clone()).await;
    let app = &f.app;
    let batch =
        json!({"batch_no": " A1 ", "mfg_date": "2026-01-01", "expiry_date": "2028-01-01", "mrp": "120"});
    let id = app
        .post(
            "/stock/adjustments",
            f.adjust(
                true,
                vec![
                    f.plain_line("10"),
                    json!({"variant_id": f.tracked, "batch": batch, "quantity": "4", "unit_cost": "25.5"}),
                ],
            ),
        )
        .await["id"]
        .clone();
    assert_eq!((f.account("1200").await, f.account("3000").await), (dec!(502), dec!(-502)));
    let rows = app.get("/stock").await;
    assert_eq!(
        (rows["total"].as_i64(), &rows["items"][1]["batch_no"], d(&rows["items"][1]["stock_value"])),
        (Some(2), &json!("A1"), dec!(102))
    );
    let a1 = rows["items"][1]["batch_id"].clone();

    app.post(
        "/stock/adjustments",
        f.adjust(
            false,
            vec![
                f.plain_line("-3"),
                json!({"variant_id": f.tracked, "batch_id": a1, "quantity": "1", "unit_cost": "30"}),
            ],
        ),
    )
    .await;
    assert_eq!((f.account("1200").await, f.account("5100").await), (dec!(412), dec!(90)));
    let moves =
        app.get(&format!("/stock/movements?variant_id={}&kind=opening", f.plain.as_str().unwrap())).await;
    assert_eq!(
        (moves["total"].as_i64(), &moves["items"][0]["ref_id"], &moves["items"][0]["reason"]),
        (Some(1), &id, &json!("count"))
    );
    assert_eq!(app.get("/stock/movements").await["total"], 4);

    for (line, code) in [
        (json!({"variant_id": f.tracked, "quantity": "1"}), 422),
        (json!({"variant_id": f.plain, "batch": batch, "quantity": "1"}), 422),
        (json!({"variant_id": f.tracked, "batch_id": a1, "batch": batch, "quantity": "1"}), 422),
        (
            json!({"variant_id": f.tracked, "batch": {"batch_no": "A1", "expiry_date": "2029-01-01"}, "quantity": "1"}),
            422,
        ),
        (
            json!({"variant_id": f.tracked, "batch": {"batch_no": "Z", "mfg_date": "2028-01-01", "expiry_date": "2027-01-01"}, "quantity": "1"}),
            422,
        ),
        (f.plain_line("0"), 422),
        (f.plain_line("1.2345"), 422),
        (json!({"variant_id": f.plain, "quantity": "9000000000", "unit_cost": "9000000000"}), 422),
        (json!({"variant_id": Uuid::now_v7(), "quantity": "1"}), 404),
        (json!({"variant_id": f.tracked, "batch_id": Uuid::now_v7(), "quantity": "1"}), 404),
        (f.plain_line("-7.001"), 409),
    ] {
        let (status, v) =
            app.call("POST", "/stock/adjustments", None, Some(f.adjust(false, vec![line.clone()]))).await;
        assert_eq!(status, code, "{line}: {v}");
    }
    app.fails(
        "POST",
        "/stock/adjustments",
        Some(f.adjust(true, vec![f.plain_line("-1")])),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.fails("POST", "/stock/adjustments", Some(f.adjust(true, vec![])), 422, "VALIDATION_FAILED").await;

    let cashier = app.as_role("Cashier").await;
    cashier
        .fails("POST", "/stock/adjustments", Some(f.adjust(false, vec![f.plain_line("1")])), 403, "FORBIDDEN")
        .await;
    let seen = cashier.get("/stock").await;
    assert!(seen["items"].as_array().unwrap().iter().all(|r| d(&r["stock_value"]).is_zero()));
    // Tracking is fixed once goods have moved.
    let p = app.get("/products?q=PLAIN").await["items"][0].clone();
    let mut edit = p.clone();
    edit["track_batches"] = json!(true);
    edit["variants"] = json!([]);
    app.fails("PUT", &format!("/products/{}", p["id"].as_str().unwrap()), Some(edit), 409, "INVALID_STATE")
        .await;
    let main = format!("/warehouses/{}", f.main.as_str().unwrap());
    app.put(&format!("/warehouses/{}", f.depot.as_str().unwrap()), json!({"code": "DEP", "name": "D", "state_code": "24", "address": null, "is_default": true, "is_active": true})).await;
    app.fails("PUT", &main, Some(json!({"code": "MAIN", "name": "M", "state_code": "24", "address": null, "is_default": false, "is_active": false})), 409, "INVALID_STATE").await;

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other
        .fails("POST", "/stock/adjustments", Some(f.adjust(false, vec![f.plain_line("1")])), 404, "NOT_FOUND")
        .await;
    let theirs = other.get("/warehouses").await[0]["id"].clone();
    let mut body = f.adjust(false, vec![f.plain_line("1")]);
    body["warehouse_id"] = theirs;
    other.fails("POST", "/stock/adjustments", Some(body), 404, "NOT_FOUND").await;
    assert_eq!(other.get("/stock").await["total"], 0);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stock_writes_happen_once_per_key(pool: PgPool) {
    let f = fixture(pool).await;
    let body = f.adjust(true, vec![f.plain_line("5")]);
    let call = || f.app.call("POST", "/stock/adjustments", Some("same-key-1"), Some(body.clone()));
    let (a, b, c) = tokio::join!(call(), call(), call());
    assert_eq!((a.0.as_u16(), &a.1, &a.1), (201, &b.1, &c.1));
    let (status, v) = f
        .app
        .call("POST", "/stock/adjustments", Some("same-key-1"), Some(f.adjust(true, vec![f.plain_line("6")])))
        .await;
    assert_eq!((status.as_u16(), &v["error"]["code"]), (409, &json!("IDEMPOTENCY_MISMATCH")));
    assert_eq!(f.on_hand(&f.main, &f.plain).await, dec!(5));

    // A receipt whose response was lost is replayed too, without a second bill.
    let r = f.receipt(
        "B-1",
        Value::Null,
        vec![json!({"variant_id": f.plain, "quantity": "2", "unit_cost": "10"})],
    );
    let (s1, v1) = f.app.call("POST", "/goods-receipts", Some("receipt-key"), Some(r.clone())).await;
    let (s2, v2) = f.app.call("POST", "/goods-receipts", Some("receipt-key"), Some(r)).await;
    assert_eq!((s1.as_u16(), s2.as_u16(), &v1), (201, 201, &v2));
    assert_eq!(f.on_hand(&f.main, &f.plain).await, dec!(7));
    f.app.assert_books_consistent().await;
    f.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn transfers_move_goods_with_their_cost(pool: PgPool) {
    let f = fixture(pool.clone()).await;
    let app = &f.app;
    app.post("/stock/adjustments", f.adjust(true, vec![
        f.plain_line("10"),
        json!({"variant_id": f.tracked, "batch": {"batch_no": "T1", "expiry_date": "2028-01-01"}, "quantity": "6", "unit_cost": "20"}),
    ])).await;
    let batch = app.get("/stock?q=T1").await["items"][0]["batch_id"].clone();
    let transfer = |from: &Value, to: &Value, lines: Value| json!({"from_warehouse_id": from, "to_warehouse_id": to, "notes": null, "lines": lines});
    let before = f.account("1200").await;
    app.post("/stock/transfers", transfer(&f.main, &f.depot, json!([
        {"variant_id": f.plain, "quantity": "4"}, {"variant_id": f.tracked, "batch_id": batch, "quantity": "6"}]))).await;
    assert_eq!((f.on_hand(&f.main, &f.plain).await, f.on_hand(&f.depot, &f.plain).await), (dec!(6), dec!(4)));
    assert_eq!(f.account("1200").await, before);
    let depot = app.get(&format!("/stock?warehouse_id={}", f.depot.as_str().unwrap())).await;
    assert_eq!(
        depot["items"].as_array().unwrap().iter().map(|r| d(&r["stock_value"])).sum::<Decimal>(),
        dec!(280)
    );
    assert_eq!(app.get("/stock").await["total"], 3, "used-up batch is hidden");

    let one = |v: &Value| json!([{"variant_id": v, "quantity": "1"}]);
    app.fails(
        "POST",
        "/stock/transfers",
        Some(transfer(&f.main, &f.main, one(&f.plain))),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.fails(
        "POST",
        "/stock/transfers",
        Some(transfer(&f.main, &f.depot, one(&f.tracked))),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.fails(
        "POST",
        "/stock/transfers",
        Some(transfer(&f.main, &json!(Uuid::now_v7()), one(&f.plain))),
        404,
        "NOT_FOUND",
    )
    .await;
    let far = app
        .post(
            "/warehouses",
            json!({"code": "FAR", "name": "Far", "state_code": "27", "gstin": common::gstin("27"),
        "address": null, "is_default": false, "is_active": true}),
        )
        .await["id"]
        .clone();
    for (from, to) in [(&f.main, &far), (&far, &f.main)] {
        let body = transfer(from, to, one(&f.plain));
        app.fails("POST", "/stock/transfers", Some(body), 409, "INVALID_STATE").await;
    }
    let much = json!([{"variant_id": f.plain, "quantity": "6.5"}]);
    app.fails("POST", "/stock/transfers", Some(transfer(&f.main, &f.depot, much)), 409, "INSUFFICIENT_STOCK")
        .await;
    app.as_role("Cashier")
        .await
        .fails("POST", "/stock/transfers", Some(transfer(&f.main, &f.depot, one(&f.plain))), 403, "FORBIDDEN")
        .await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn opposite_transfers_do_not_deadlock_or_oversell(pool: PgPool) {
    let f = fixture(pool).await;
    let second = product(&f.app, "SECOND", "5", false, "0").await;
    for w in [&f.main, &f.depot] {
        f.app
            .post(
                "/stock/adjustments",
                json!({"warehouse_id": w, "opening": true, "reason": "o", "lines": [
            {"variant_id": f.plain, "quantity": "10"}, {"variant_id": second, "quantity": "10"}]}),
            )
            .await;
    }
    let run = |from: &Value, to: &Value, swap: bool| {
        let mut lines = vec![
            json!({"variant_id": f.plain, "quantity": "3"}),
            json!({"variant_id": second, "quantity": "3"}),
        ];
        if swap {
            lines.reverse();
        }
        let body = json!({"from_warehouse_id": from, "to_warehouse_id": to, "notes": null, "lines": lines});
        let app = f.app.clone();
        tokio::spawn(async move { app.call("POST", "/stock/transfers", None, Some(body)).await })
    };
    let mut jobs = vec![];
    for i in 0..4 {
        jobs.push(run(&f.main, &f.depot, i % 2 == 0));
        jobs.push(run(&f.depot, &f.main, i % 2 == 1));
    }
    for j in jobs {
        let (status, v) = j.await.unwrap();
        assert!(status == 201 || v["error"]["code"] == "INSUFFICIENT_STOCK", "{status} {v}");
    }
    assert_eq!(f.on_hand(&f.main, &f.plain).await + f.on_hand(&f.depot, &f.plain).await, dec!(20));
    f.app.assert_books_consistent().await;
    f.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn low_and_expiring_stock(pool: PgPool) {
    let f = fixture(pool).await;
    let low = |w: &str| format!("/stock?low=true{w}");
    let v = f.app.get(&low("")).await;
    assert_eq!(
        (v["total"].as_i64(), &v["items"][0]["sku"], d(&v["items"][0]["on_hand"])),
        (Some(1), &json!("PLAIN"), dec!(0))
    );
    f.app.post("/stock/adjustments", f.adjust(true, vec![f.plain_line("11")])).await;
    assert_eq!(f.app.get(&low("")).await["total"], 0);
    let depot = format!("&warehouse_id={}", f.depot.as_str().unwrap());
    assert_eq!(f.app.get(&low(&depot)).await["items"][0]["warehouse_name"], "Depot");
    f.app.post("/stock/adjustments", f.adjust(false, vec![f.plain_line("-1")])).await;
    assert_eq!(d(&f.app.get(&low("")).await["items"][0]["on_hand"]), dec!(10));

    let today = chrono::Utc::now().date_naive();
    let lines = [("OLD", -5), ("SOON", 30), ("LATE", 200)].map(|(no, days)| {
        let e = today + chrono::Duration::days(days);
        json!({"variant_id": f.tracked, "batch": {"batch_no": no, "expiry_date": e}, "quantity": "1"})
    });
    f.app.post("/stock/adjustments", f.adjust(true, lines.to_vec())).await;
    let e = f.app.get("/stock?expiring_days=90").await;
    let names: Vec<_> =
        e["items"].as_array().unwrap().iter().map(|r| r["batch_no"].as_str().unwrap()).collect();
    assert_eq!(names, ["OLD", "SOON"]);
    f.app.fails("GET", "/stock?expiring_days=-1", None, 422, "VALIDATION_FAILED").await;
    let dash = f.app.get("/reports/dashboard").await;
    assert_eq!((dash["low_stock_count"].as_i64(), dash["expiring_batch_count"].as_i64()), (Some(1), Some(2)));
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_batchless_shortfall_can_be_cleared(pool: PgPool) {
    use businessos_contracts::inventory::MovementKind;
    use businessos_server::{auth::Session, db::Db, kernel::stock};
    let f = fixture(pool.clone()).await;
    let s =
        Session { org_id: f.app.org, user_id: f.app.user, territory_id: None, permissions: vec!["*".into()] };
    let id = |v: &Value| v.as_str().unwrap().parse::<Uuid>().unwrap();
    let mut tx = Db::new(pool).tenant(s.org_id).await.unwrap();
    let src =
        stock::Source { kind: MovementKind::Sale, ref_type: "test", ref_id: Uuid::now_v7(), reason: None };
    let sold = stock::issue_fefo(
        &mut tx,
        &s,
        id(&f.main),
        &[(id(&f.tracked), dec!(3))],
        "2026-06-01".parse().unwrap(),
        true,
        src,
        &mut vec![],
    )
    .await
    .unwrap();
    // Costed at the purchase price until it arrives.
    assert_eq!((sold[0][0].shortfall.is_some(), sold[0][0].cost), (true, dec!(120)));
    stock::post_shortfall_cost(&mut tx, &s, "2026-06-01".parse().unwrap(), (src.ref_id, "test"), dec!(120))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let line = |q: &str| vec![json!({"variant_id": f.tracked, "quantity": q})];
    f.app
        .fails("POST", "/stock/adjustments", Some(f.adjust(false, line("4"))), 422, "VALIDATION_FAILED")
        .await;
    f.app.post("/stock/adjustments", f.adjust(false, line("3"))).await;
    assert_eq!(f.on_hand(&f.main, &f.tracked).await, dec!(0));
    f.app.assert_books_consistent().await;
    f.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn purchase_order_received_in_parts(pool: PgPool) {
    let f = fixture(pool.clone()).await;
    let app = &f.app;
    let po = f.order(json!([{"variant_id": f.plain, "quantity": "10", "unit_cost": "50"}, {"variant_id": f.tracked, "quantity": "5", "unit_cost": "20"}])).await;
    assert_eq!(
        (d(&po["taxable_total"]), d(&po["tax_total"]), d(&po["grand_total"])),
        (dec!(600), dec!(65), dec!(665))
    );
    assert!(po["po_no"].as_str().unwrap().starts_with("PO/"));
    let po_path = format!("/purchase-orders/{}", po["id"].as_str().unwrap());
    assert_eq!(app.get(&po_path).await, po);
    assert_eq!(app.get("/purchase-orders?status=ordered").await["items"][0]["items"], json!([]));
    let (i1, i2) = (&po["items"][0]["id"], &po["items"][1]["id"]);
    let line = |item: &Value, v: &Value, q: &str, cost: &str, batch: Value| json!({"purchase_order_item_id": item, "variant_id": v, "batch": batch, "quantity": q, "unit_cost": cost});
    let b1 = json!({"batch_no": "B1", "expiry_date": "2028-01-01"});

    for (items, status) in [
        (vec![line(i1, &f.plain, "10.5", "50", Value::Null)], 422),
        (vec![line(i1, &f.plain, "6", "50", Value::Null), line(i1, &f.plain, "5", "50", Value::Null)], 422),
        (vec![line(i1, &f.tracked, "1", "50", b1.clone())], 422),
        (vec![line(i2, &f.tracked, "1", "50", Value::Null)], 422),
        (vec![line(&Value::Null, &f.plain, "1", "50", Value::Null)], 422),
        (vec![line(&json!(Uuid::now_v7()), &f.plain, "1", "50", Value::Null)], 404),
    ] {
        let (s, v) =
            app.call("POST", "/goods-receipts", None, Some(f.receipt("BAD", po["id"].clone(), items))).await;
        assert_eq!(s, status, "{v}");
    }
    let mut wrong = f.receipt("BAD", po["id"].clone(), vec![line(i1, &f.plain, "1", "50", Value::Null)]);
    wrong["warehouse_id"] = f.depot.clone();
    let e = app.fails("POST", "/goods-receipts", Some(wrong), 422, "VALIDATION_FAILED").await;
    assert!(e["error"]["fields"]["warehouse_id"].is_string());

    // Billed at a different cost than ordered; two batches of one line.
    let r = app
        .post(
            "/goods-receipts",
            f.receipt(
                " S-1 ",
                po["id"].clone(),
                vec![
                    line(i1, &f.plain, "4", "49.99", Value::Null),
                    line(i2, &f.tracked, "2", "20", b1.clone()),
                    line(i2, &f.tracked, "1", "20", json!({"batch_no": "B2"})),
                ],
            ),
        )
        .await;
    assert_eq!(
        (d(&r["taxable_total"]), d(&r["cgst_total"]), d(&r["sgst_total"]), d(&r["igst_total"])),
        (dec!(259.96), dec!(13.5), dec!(13.5), dec!(0))
    );
    assert_eq!((&r["supplier_invoice_no"], d(&r["grand_total"])), (&json!("S-1"), dec!(286.96)));
    assert_eq!(
        (f.account("1200").await, f.account("1300").await, f.account("2000").await),
        (dec!(259.96), dec!(13.5), dec!(-286.96))
    );
    let now = app.get(&po_path).await;
    assert_eq!(
        (&now["status"], d(&now["items"][0]["received_qty"])),
        (&json!("partially_received"), dec!(4))
    );
    app.fails("POST", &format!("{po_path}/cancel"), None, 409, "INVALID_STATE").await;
    let again = f.receipt("S-1", po["id"].clone(), vec![line(i1, &f.plain, "1", "50", Value::Null)]);
    app.fails("POST", "/goods-receipts", Some(again), 409, "DUPLICATE").await;

    // Two people receive the last 6 at once: only one can.
    let (a, b) = (
        f.receipt("S-2", po["id"].clone(), vec![line(i1, &f.plain, "6", "50", Value::Null)]),
        f.receipt("S-3", po["id"].clone(), vec![line(i1, &f.plain, "6", "50", Value::Null)]),
    );
    let (x, y) = tokio::join!(
        app.call("POST", "/goods-receipts", None, Some(a)),
        app.call("POST", "/goods-receipts", None, Some(b))
    );
    let mut codes = [x.0.as_u16(), y.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [201, 422], "{x:?} {y:?}");
    app.post(
        "/goods-receipts",
        f.receipt("S-4", po["id"].clone(), vec![line(i2, &f.tracked, "2", "20", b1)]),
    )
    .await;
    assert_eq!(app.get(&po_path).await["status"], "received");
    let more = f.receipt("S-5", po["id"].clone(), vec![line(i1, &f.plain, "1", "50", Value::Null)]);
    app.fails("POST", "/goods-receipts", Some(more), 409, "INVALID_STATE").await;
    assert_eq!(
        (f.on_hand(&f.main, &f.plain).await, f.on_hand(&f.main, &f.tracked).await),
        (dec!(10), dec!(5))
    );
    assert_eq!(app.get("/goods-receipts?q=S-").await["total"], 3);
    let ledger = app.get(&format!("/suppliers/{}/ledger", f.supplier.as_str().unwrap())).await;
    assert_eq!(d(&ledger["closing_balance"]), -f.account("2000").await);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("GET", &po_path, None, 404, "NOT_FOUND").await;
    other.fails("POST", &format!("{po_path}/cancel"), None, 404, "NOT_FOUND").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn direct_receipts_and_order_rules(pool: PgPool) {
    let f = fixture(pool).await;
    let app = &f.app;
    let line = json!({"variant_id": f.plain, "quantity": "3", "unit_cost": "33.3333"});
    let far = supplier(app, "27").await;
    let mut r = f.receipt("I-1", Value::Null, vec![line.clone()]);
    r["supplier_id"] = far.clone();
    let out = app.post("/goods-receipts", r.clone()).await;
    assert_eq!(
        (d(&out["taxable_total"]), d(&out["igst_total"]), d(&out["cgst_total"])),
        (dec!(100), dec!(12), dec!(0))
    );
    assert_eq!((f.account("1302").await, f.account("1200").await), (dec!(12), dec!(100)));

    let mut future = f.receipt("I-2", Value::Null, vec![line.clone()]);
    future["supplier_invoice_date"] = json!("2999-01-01");
    app.fails("POST", "/goods-receipts", Some(future), 422, "VALIDATION_FAILED").await;
    let mut unknown = f.receipt("I-2", Value::Null, vec![line.clone()]);
    unknown["supplier_id"] = app.get("/customers").await["items"][0]["id"].clone();
    app.fails("POST", "/goods-receipts", Some(unknown), 404, "NOT_FOUND").await;
    app.as_role("Accountant")
        .await
        .fails(
            "POST",
            "/goods-receipts",
            Some(f.receipt("I-3", Value::Null, vec![line.clone()])),
            403,
            "FORBIDDEN",
        )
        .await;
    app.as_role("Cashier").await.fails("GET", "/purchase-orders", None, 403, "FORBIDDEN").await;

    let po = f.order(json!([{"variant_id": f.plain, "quantity": "1", "unit_cost": "1"}])).await;
    let path = format!("/purchase-orders/{}/cancel", po["id"].as_str().unwrap());
    let (s, v) = app.call("POST", &path, None, None).await;
    assert_eq!((s.as_u16(), &v["status"]), (200, &json!("cancelled")));
    app.fails("POST", &path, None, 409, "INVALID_STATE").await;
    let item = json!({"purchase_order_item_id": po["items"][0]["id"], "variant_id": f.plain, "quantity": "1", "unit_cost": "1"});
    app.fails(
        "POST",
        "/goods-receipts",
        Some(f.receipt("I-4", po["id"].clone(), vec![item])),
        409,
        "INVALID_STATE",
    )
    .await;
    let body = json!({"supplier_id": f.supplier, "warehouse_id": f.main, "expected_date": null, "notes": null, "items": []});
    app.fails("POST", "/purchase-orders", Some(body), 422, "VALIDATION_FAILED").await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn no_input_credit_from_unregistered_suppliers(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let wh = app.get("/warehouses").await[0]["id"].clone();
    let supplier = app
        .post("/suppliers", json!({"name": "Village herb collector", "state_code": "24", "credit_days": 0}))
        .await;
    let product = app.post("/products", json!({"name": "Dried amla", "gst_rate": "5", "unit": "kg", "track_batches": false,
        "is_active": true, "variants": [{"sku": "AMLA", "name": "", "sale_price": "100", "sale_price_includes_tax": true,
        "purchase_price": "50", "reorder_level": "0", "is_active": true}]})).await;
    let variant = &product["variants"][0]["id"];
    let po = app
        .post(
            "/purchase-orders",
            json!({"supplier_id": supplier["id"], "warehouse_id": wh,
        "items": [{"variant_id": variant, "quantity": "10", "unit_cost": "50"}]}),
        )
        .await;
    assert_eq!(po["tax_total"], "0");
    let grn = app.post("/goods-receipts", json!({"purchase_order_id": po["id"], "supplier_id": supplier["id"], "warehouse_id": wh,
        "supplier_invoice_no": "7", "supplier_invoice_date": "2026-01-01",
        "items": [{"purchase_order_item_id": po["items"][0]["id"], "variant_id": variant, "quantity": "10", "unit_cost": "50"}]})).await;
    assert_eq!((&grn["cgst_total"], &grn["grand_total"]), (&json!("0"), &json!("500.00")));
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_used_warehouse_cannot_move_to_another_state(pool: PgPool) {
    let f = fixture(pool).await;
    let wh = |state: &str| json!({"code": "NEW", "name": "New", "state_code": state, "gstin": null, "address": null, "is_default": false, "is_active": true});
    let id = f.app.post("/warehouses", wh("24")).await["id"].as_str().unwrap().to_owned();
    f.app.put(&format!("/warehouses/{id}"), wh("27")).await;
    f.app.put(&format!("/warehouses/{id}"), wh("24")).await;
    let product = f.app.post("/products", json!({"name": "Oil", "gst_rate": "5", "unit": "pcs", "track_batches": false,
        "is_active": true, "variants": [{"sku": "OIL", "name": "", "sale_price": "10", "sale_price_includes_tax": true,
        "purchase_price": "5", "reorder_level": "0", "is_active": true}]})).await;
    f.app
        .post(
            "/stock/adjustments",
            json!({"warehouse_id": id, "opening": true, "reason": "opening",
        "lines": [{"variant_id": product["variants"][0]["id"], "quantity": "1"}]}),
        )
        .await;
    f.app.fails("PUT", &format!("/warehouses/{id}"), Some(wh("27")), 409, "INVALID_STATE").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn gst_paid_by_an_unregistered_business_is_part_of_the_cost(pool: PgPool) {
    let f = fixture(pool).await;
    let app = &f.app;
    app.put(
        "/organization",
        json!({"name": "Small shop", "legal_name": null, "gstin": null, "state_code": "24",
        "address": null, "phone": null, "email": null}),
    )
    .await;
    let grn = app
        .post(
            "/goods-receipts",
            json!({"supplier_id": f.supplier, "warehouse_id": f.main, "supplier_invoice_no": "9",
                "supplier_invoice_date": "2026-01-01",
                "items": [{"variant_id": f.plain, "quantity": "10", "unit_cost": "50"}]}),
        )
        .await;
    assert_eq!(
        (d(&grn["cgst_total"]), d(&grn["grand_total"])),
        (dec!(30), dec!(560)),
        "the supplier's bill as billed"
    );
    assert_eq!((f.account("1300").await, f.account("1301").await), (dec!(0), dec!(0)));
    let stock = app.get(&format!("/stock?variant_id={}", f.plain.as_str().unwrap())).await;
    assert_eq!(d(&stock["items"][0]["stock_value"]), dec!(560));
    let gst = app.get("/reports/gst-summary").await;
    assert_eq!(d(&gst["input_tax"]), dec!(0));
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
