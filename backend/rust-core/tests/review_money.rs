//! Second review of the QA fixes: closed periods, offline bills, supplier invoices and GST registration.
mod common;
mod sales_support;

use chrono::{Days, NaiveDate, Utc};
use common::{TestApp, gstin};
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn today(shop: &Shop) -> NaiveDate {
    businessos_server::kernel::today(&mut shop.tx().await).await.unwrap()
}
/// Noon in India.
fn noon(day: NaiveDate) -> String {
    format!("{day}T06:30:00Z")
}
async fn till(app: &TestApp) -> Value {
    app.post("/sync/devices", json!({"name": "Till"})).await
}
fn item(variant: Uuid, qty: &str, price: &str) -> Value {
    json!({"variant_id": variant, "quantity": qty, "unit_price": price, "price_includes_tax": false, "gst_rate": "0"})
}
fn bill(till: &Value, serial: i64, day: NaiveDate, items: Vec<Value>, total: &str) -> Value {
    let no = businessos_domain::numbering::document_no(till["code"].as_str().unwrap(), day, serial);
    let paid: Decimal = total.parse().unwrap();
    let tenders = if paid.is_zero() { json!([]) } else { json!([{"method": "cash", "amount": total}]) };
    json!({"id": Uuid::now_v7(), "items": items, "tenders": tenders,
        "offline": {"device_id": till["id"], "invoice_no": no, "billed_at": noon(day), "grand_total": total}})
}
async fn push(app: &TestApp, kind: &str, payload: Value) -> Value {
    let m = json!({"id": Uuid::now_v7(), "kind": kind, "payload": payload, "created_at": Utc::now()});
    app.post("/sync/push", json!({"device_id": null, "mutations": [m]})).await["results"][0].clone()
}
async fn close(app: &TestApp, until: Option<NaiveDate>) {
    app.put("/accounting/closed-period", json!({"closed_until": until})).await;
}

// ---------------------------------------------------------------- QA-02

/// Every document that carries its own date, straight and through sync.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn dated_documents_are_refused_in_a_closed_period(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let v = shop.product("A", "0", "10", false).await;
    shop.stock(v, None, "10", "5").await;
    let c = shop.customer("C", "24", None, 0).await;
    let s = app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    let t = till(app).await;
    let day = today(&shop).await - Days::new(5);
    let pay = |party: Value, direction: &str, at: String| json!({"id": Uuid::now_v7(), "direction": direction, "party_id": party, "method": "cash", "amount": "10", "paid_at": at});
    app.post("/payments", pay(json!(c), "in", noon(day))).await;
    close(app, Some(day)).await;
    for body in [
        pay(json!(c), "in", noon(day)),
        pay(json!(c), "out", noon(day)),
        pay(s["id"].clone(), "out", noon(day)),
        // The last second of the day in India, which is still the same day in UTC.
        pay(json!(c), "in", format!("{day}T18:29:59Z")),
    ] {
        app.fails("POST", "/payments", Some(body.clone()), 409, "PERIOD_CLOSED").await;
        assert_eq!(push(app, "payment.create", body).await["error_code"], "PERIOD_CLOSED");
    }
    let old = bill(&t, 1, day, vec![item(v, "1", "10")], "10");
    app.fails("POST", "/pos/sales", Some(old.clone()), 409, "PERIOD_CLOSED").await;
    assert_eq!(push(app, "pos_sale.create", old.clone()).await["error_code"], "PERIOD_CLOSED");
    app.post("/payments", pay(json!(c), "in", format!("{day}T18:30:00Z"))).await;
    // The bill is not lost: once the period is open again a new mutation books it.
    close(app, None).await;
    assert_eq!(push(app, "pos_sale.create", old).await["status"], "applied");
    app.assert_books_consistent().await;
}

/// Free goods with no known cost post nothing, so nothing checks the closing date.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_free_bill_cannot_enter_a_closed_period(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("Sample", "12", "10", false).await;
    let t = till(&shop.app).await;
    let day = today(&shop).await - Days::new(5);
    close(&shop.app, Some(day)).await;
    let path = format!("/reports/gst-summary?from={day}&to={day}");
    let before = shop.app.get(&path).await;
    let body = bill(&t, 1, day, vec![item(v, "3", "0")], "0");
    let (status, got) = shop.app.call("POST", "/pos/sales", None, Some(body)).await;
    let after = shop.app.get(&path).await;
    assert_eq!(before, after, "{status}: invoice {} entered the closed period", got["invoice"]["invoice_no"]);
    assert_eq!(status, 409, "{got}");
}

/// Later returns, advances, receipts and corrections leave the reports of a closed period alone.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn later_documents_leave_a_closed_period_alone(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let v = shop.product("A", "0", "10", false).await;
    let c = shop.customer("C", "24", None, 0).await;
    let s = app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    let t = till(app).await;
    let day = today(&shop).await - Days::new(5);
    // Sold below zero on credit, with an advance on account.
    let mut sold = bill(&t, 1, day, vec![item(v, "5", "10")], "50");
    (sold["customer_id"], sold["tenders"]) = (json!(c), json!([]));
    let sold = app.post("/pos/sales", sold).await;
    app.post("/payments", json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "30", "paid_at": noon(day), "allocations": []})).await;
    close(app, Some(day)).await;
    let reports = async || {
        let mut all = vec![];
        for path in [
            format!("/accounting/trial-balance?as_of={day}"),
            format!("/reports/gst-summary?from={day}&to={day}"),
            format!("/customers/{c}/ledger?from={day}&to={day}"),
        ] {
            all.push(app.get(&path).await);
        }
        let dash = app.get(&format!("/reports/dashboard?from={day}&to={day}")).await;
        all.push(json!([
            dash["net_sales"],
            dash["collections"],
            dash["invoice_count"],
            dash["sales_by_day"]
        ]));
        all
    };
    let before = reports().await;
    app.post(
        "/goods-receipts",
        json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": "1",
        "supplier_invoice_date": day, "items": [{"variant_id": v, "quantity": "10", "unit_cost": "6"}]}),
    )
    .await;
    app.post(&format!("/customers/{c}/apply-advance"), json!({})).await;
    let line = &sold["invoice"]["items"][0]["id"];
    app.post(
        &format!("/invoices/{}/returns", sold["invoice"]["id"].as_str().unwrap()),
        json!({"reason": "x", "items": [{"invoice_item_id": line, "quantity": "2", "restock": true}]}),
    )
    .await;
    app.post(
        "/stock/adjustments",
        json!({"warehouse_id": shop.warehouse, "reason": "count", "opening": false,
        "lines": [{"variant_id": v, "quantity": "-1"}]}),
    )
    .await;
    assert_eq!(before, reports().await);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

/// A body without the field, or with a misspelt one, must not open the books.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn an_empty_request_does_not_open_the_books(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let day = today(&shop).await - Days::new(5);
    close(&shop.app, Some(day)).await;
    let (status, _) = shop
        .app
        .call("PUT", "/accounting/closed-period", None, Some(json!({"closed_untill": day.to_string()})))
        .await;
    let now = shop.app.get("/accounting/closed-period").await;
    assert_eq!(now["closed_until"], day.to_string(), "PUT with a misspelt field answered {status}");
}

/// Posting and closing at the same time: no deadlock, and nothing lands in the period after it was closed.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn closing_while_posting(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    shop.stock(v, None, "1000", "5").await;
    let c = shop.customer("C", "24", None, 0).await;
    let day = today(&shop).await - Days::new(5);
    let mut tasks = tokio::task::JoinSet::new();
    for n in 0..60 {
        let app = shop.app.clone();
        tasks.spawn(async move {
            let (path, body) = match n % 3 {
                0 => ("/payments", json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "1", "paid_at": noon(day)})),
                1 => ("/payments", json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "1"})),
                _ => ("/pos/sales", json!({"id": Uuid::now_v7(), "items": [line(v, "1")], "tenders": [{"method": "cash", "amount": "10"}]})),
            };
            let (status, v) = app.call("POST", path, None, Some(body)).await;
            (status.as_u16(), v)
        });
        if n % 6 == 3 {
            let app = shop.app.clone();
            tasks.spawn(async move {
                let until = (n % 12 == 3).then_some(day);
                let body = json!({"closed_until": until});
                let (status, v) = app.call("PUT", "/accounting/closed-period", None, Some(body)).await;
                (status.as_u16(), v)
            });
        }
    }
    let mut refused = 0;
    while let Some(r) = tasks.join_next().await {
        let (status, v) = r.unwrap();
        assert!(status < 300 || v["error"]["code"] == "PERIOD_CLOSED", "{status} {v}");
        refused += (status == 409) as u32;
    }
    println!("{refused} refused");
    shop.app.assert_books_consistent().await;

    // A posting that is still open makes closing wait, and is part of what was closed.
    let mut open = shop.tx().await;
    close(&shop.app, None).await;
    let entry = |lines| businessos_server::kernel::ledger::Entry {
        date: day,
        ref_type: "test",
        ref_id: Uuid::now_v7(),
        narration: "x".into(),
        lines,
    };
    use businessos_server::kernel::ledger::{Account, credit, debit, post};
    let lines = || vec![debit(Account::Cash, dec!(1)), credit(Account::Sales, dec!(1))];
    post(&mut open, &shop.s, entry(lines())).await.unwrap();
    let app = shop.app.clone();
    let closing = tokio::spawn(async move { close(&app, Some(day)).await });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!closing.is_finished(), "closed over a posting in progress");
    open.commit().await.unwrap();
    closing.await.unwrap();
    assert!(post(&mut shop.tx().await, &shop.s, entry(lines())).await.is_err());
}

// ---------------------------------------------------------------- QA-03, QA-04

const DIFFERENCES: &str =
    "SELECT count(*) FROM audit_log WHERE action = 'offline_bill.accepted_with_differences'";

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn differences_are_audited_straight_and_through_sync(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "1000", false).await;
    let cashier = shop.app.as_role("Cashier").await;
    let t = till(&cashier).await;
    let day = today(&shop).await;
    cashier.post("/pos/sales", bill(&t, 1, day, vec![item(v, "1", "1")], "1")).await;
    assert_eq!(shop.count(DIFFERENCES).await, 1);
    let r = push(&cashier, "pos_sale.create", bill(&t, 2, day, vec![item(v, "1", "1")], "1")).await;
    assert_eq!((&r["status"], shop.count(DIFFERENCES).await), (&json!("applied"), 2), "{r}");
    let whole = "SELECT count(*) FROM audit_log WHERE action = 'offline_bill.accepted_with_differences'
         AND entity_id IS NOT NULL AND user_id IS NOT NULL AND details->>'invoice_no' <> '' AND jsonb_array_length(details->'differences') = 3";
    assert_eq!(shop.count(whole).await, 2, "price, GST rate and stock of both bills");
}

/// The list price with 100 % off is the same loss as a price of zero.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn an_offline_discount_is_audited_like_a_price(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "1000", false).await;
    shop.stock(v, None, "10", "600").await;
    let cashier = shop.app.as_role("Cashier").await;
    let t = till(&cashier).await;
    let mut i = item(v, "5", "1000");
    i["discount_percent"] = json!("100");
    let got = cashier.post("/pos/sales", bill(&t, 1, today(&shop).await, vec![i], "0")).await;
    assert!(
        shop.count(DIFFERENCES).await > 0,
        "5 x 1000 left for {} with warnings {} and no audit entry",
        got["invoice"]["totals"]["grand_total"],
        got["warnings"]
    );
}

/// A till belongs to a warehouse; a bill that takes the goods from another one is a difference.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_bill_from_another_warehouse_is_audited(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    shop.stock(v, None, "10", "6").await;
    let other = shop
        .app
        .post(
            "/warehouses",
            json!({"code": "W2", "name": "Two", "state_code": "24", "is_default": false, "is_active": true}),
        )
        .await;
    let t = shop.app.post("/sync/devices", json!({"name": "Till", "warehouse_id": other["id"]})).await;
    let cashier = shop.app.as_role("Cashier").await;
    let mut b = bill(&t, 1, today(&shop).await, vec![item(v, "1", "10")], "10");
    b["warehouse_id"] = json!(shop.warehouse);
    let (status, got) = cashier.call("POST", "/pos/sales", None, Some(b)).await;
    assert!(
        status.is_client_error() || shop.count(DIFFERENCES).await > 0,
        "{status}, warnings {}",
        got["warnings"]
    );
}

/// WORKFLOWS.md, "Closed periods and back dates": a bill that differs in credit is still booked.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn an_offline_credit_bill_over_the_limit_is_booked(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    shop.stock(v, None, "10", "6").await;
    let c = shop.customer("C", "24", Some("5"), 0).await;
    let t = till(&shop.app).await;
    let mut b = bill(&t, 1, today(&shop).await, vec![item(v, "1", "10")], "10");
    (b["customer_id"], b["tenders"]) = (json!(c), json!([]));
    let r = push(&shop.app, "pos_sale.create", b).await;
    assert_eq!(r["status"], "applied", "{r}");
}

/// 101 free bills, each within the allowed gap, use up another till's numbers.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stepping_the_serial_cannot_exhaust_a_till(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    let t = till(&shop.app).await;
    let other = shop.app.as_role("Cashier").await;
    let day = today(&shop).await;
    let mut serial = 0;
    let mut bills = 0;
    while serial < 999_999 {
        serial = (serial + 10_000).min(999_999);
        let (status, _) = other
            .call("POST", "/pos/sales", None, Some(bill(&t, serial, day, vec![item(v, "0.001", "0")], "0")))
            .await;
        if status.is_client_error() {
            return;
        }
        bills += 1;
    }
    panic!("{bills} bills worth nothing moved the till to {serial}; it has no numbers left this year");
}

// ---------------------------------------------------------------- QA-06

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn supplier_invoice_numbers_at_the_edges(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    let s = shop.app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    let post = async |no: &str, day: &str| {
        let b = json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": no,
            "supplier_invoice_date": day, "items": [{"variant_id": v, "quantity": "1", "unit_cost": "10"}]});
        let (status, v) = shop.app.call("POST", "/goods-receipts", None, Some(b)).await;
        (status.as_u16(), v["error"]["message"].as_str().unwrap_or("").to_owned())
    };
    assert_eq!(post("A/7", "2026-03-31").await.0, 201);
    assert_eq!(post("A/7", "2026-04-01").await.0, 201);
    let (status, message) = post(" a/7 ", "2025-04-01").await;
    assert_eq!((status, message.contains("already been booked")), (409, true), "{message}");
    assert_eq!(post("A/7", "2025-03-31").await.0, 201);
    assert_eq!(post("a/7", "2024-04-01").await.0, 409);
}

// ---------------------------------------------------------------- QA-10

async fn set_gstin(app: &TestApp, gstin: Option<String>) {
    app.put("/organization", json!({"name": "Test Pharma", "state_code": "24", "gstin": gstin})).await;
}
fn tax(v: &Value) -> Decimal {
    ["cgst_total", "sgst_total", "igst_total"].iter().map(|k| d(&v["totals"][k])).sum()
}

/// A new number of the same state, or a number of the warehouse itself, keeps the tax right.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn another_gstin_is_not_a_lost_registration(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let c = shop.customer("C", "27", None, 0).await;
    let order = shop.approved(c, vec![line(v, "1")]).await;
    let new = ('0'..='9')
        .chain('A'..='Z')
        .map(|x| format!("24BBPFU0939F1Z{x}"))
        .find(|g| businessos_server::kernel::validate::is_gstin(g))
        .unwrap();
    set_gstin(&shop.app, Some(new.clone())).await;
    let i = shop.app.post(&format!("/orders/{order}/invoice"), json!({})).await;
    assert_eq!((i["seller"]["gstin"].as_str(), tax(&i)), (Some(new.as_str()), dec!(18)));
    // The organization loses its number, the warehouse has its own.
    let order = shop.approved(c, vec![line(v, "1")]).await;
    let w = json!({"code": "MAIN", "name": "Main", "state_code": "24", "gstin": gstin("24"), "is_default": true, "is_active": true});
    shop.app.put(&format!("/warehouses/{}", shop.warehouse), w).await;
    set_gstin(&shop.app, None).await;
    let i = shop.app.post(&format!("/orders/{order}/invoice"), json!({})).await;
    assert_eq!((i["seller"]["gstin"].as_str(), tax(&i)), (Some(gstin("24").as_str()), dec!(18)));
}

/// The number is taken away while orders are invoiced: no invoice has tax without a number.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn registration_changes_while_invoicing(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "100", "5").await;
    let c = shop.customer("C", "24", None, 0).await;
    let mut orders = vec![];
    for _ in 0..12 {
        orders.push(shop.approved(c, vec![line(v, "1")]).await);
    }
    let mut tasks = tokio::task::JoinSet::new();
    for (n, order) in orders.into_iter().enumerate() {
        let app = shop.app.clone();
        tasks.spawn(async move {
            app.call("POST", &format!("/orders/{order}/invoice"), None, Some(json!({}))).await.0.as_u16()
        });
        let app = shop.app.clone();
        tasks.spawn(async move {
            set_gstin(&app, (n % 2 == 1).then(|| gstin("24"))).await;
            200
        });
    }
    let mut seen = std::collections::BTreeMap::new();
    while let Some(r) = tasks.join_next().await {
        *seen.entry(r.unwrap()).or_insert(0) += 1;
    }
    println!("{seen:?}");
    assert!(seen.keys().all(|s| [200, 201, 409].contains(s)), "{seen:?}");
    let wrong = "SELECT count(*) FROM invoices WHERE (seller->>'gstin' IS NULL) <> (cgst_total = 0)";
    assert_eq!(shop.count(wrong).await, 0);
    shop.app.assert_books_consistent().await;
}
