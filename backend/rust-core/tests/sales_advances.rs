mod common;
mod sales_support;
use businessos_domain::numbering::document_no;
use chrono::{Duration, FixedOffset, Utc};
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d, id, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn pay(direction: &str, party: Uuid, amount: &str) -> Value {
    json!({"direction": direction, "party_id": party, "method": "cash", "amount": amount, "allocations": []})
}

async fn available(shop: &Shop, customer: Uuid) -> Decimal {
    d(&shop.app.get(&format!("/customers/{customer}/advance")).await["available"])
}

/// The aging report must explain the Receivable account, in total and per customer.
async fn assert_aging_matches_ledger(shop: &Shop) -> Vec<Value> {
    let rows = shop.app.get("/reports/receivables-aging").await.as_array().unwrap().clone();
    let trial = shop.app.get("/accounting/trial-balance").await;
    let account = trial["rows"].as_array().unwrap().iter().find(|r| r["code"] == "1100");
    let ledger = account.map_or(dec!(0), |r| d(&r["debit"]) - d(&r["credit"]));
    assert_eq!(rows.iter().map(|r| d(&r["total"])).sum::<Decimal>(), ledger);
    for r in &rows {
        assert_eq!(d(&r["total"]), shop.balance("1100", Some(id(&r["customer_id"]))).await, "{r}");
        let buckets = ["current", "days_1_30", "days_31_60", "days_61_90", "days_over_90"];
        assert_eq!(buckets.iter().map(|b| d(&r[*b])).sum::<Decimal>(), d(&r["total"]));
    }
    rows
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn advances_are_applied_and_refunded_oldest_first(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "100", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let other = shop.customer("Other", "24", None, 0).await;
    let apply = format!("/customers/{c}/apply-advance");
    assert_eq!(available(&shop, c).await, dec!(0));
    app.fails("POST", "/payments", Some(pay("out", c, "1")), 422, "VALIDATION_FAILED").await;

    // Paid 500 for 5, 4 come back: a credit note worth 400 with nothing to settle, then 150 on account.
    let first = shop.invoiced(c, vec![line(a, "5")]).await;
    app.post("/payments", json!({"direction": "in", "party_id": c, "method": "upi", "amount": "500"})).await;
    let back = json!({"reason": "expired", "items": [{"invoice_item_id": first["items"][0]["id"], "quantity": "4", "restock": true}]});
    let note = app.post(&format!("/invoices/{}/returns", id(&first["id"])), back).await;
    assert_eq!(
        (d(&note["grand_total"]), d(&note["settled_on_invoice"]), d(&note["round_off"])),
        (dec!(400), dec!(0), dec!(0))
    );
    let receipt = app.post("/payments", pay("in", c, "150")).await;
    assert_eq!(available(&shop, c).await, dec!(550));
    let rows = assert_aging_matches_ledger(&shop).await;
    assert_eq!((rows.len(), d(&rows[0]["current"])), (1, dec!(-550)));

    let x = id(&shop.invoiced(c, vec![line(a, "2")]).await["id"]);
    // Only an offline bill can be dated in the past.
    let till = app.post("/sync/devices", json!({"name": "Till"})).await;
    let sold = Utc::now() - Duration::days(40);
    let day = sold.with_timezone(&FixedOffset::east_opt(19_800).unwrap()).date_naive();
    let y = Uuid::now_v7();
    let bill = json!({"id": y, "customer_id": c, "tenders": [],
        "items": [{"variant_id": a, "quantity": "3", "unit_price": "100", "price_includes_tax": false}],
        "offline": {"device_id": till["id"], "billed_at": sold, "grand_total": "300", "invoice_no": document_no("P01", day, 1)}});
    app.post("/pos/sales", bill).await;
    let foreign = id(&shop.invoiced(other, vec![line(a, "1")]).await["id"]);
    let rows = assert_aging_matches_ledger(&shop).await;
    let medico = rows.iter().find(|r| r["customer_name"] == "Medico").unwrap();
    assert_eq!(
        (d(&medico["current"]), d(&medico["days_31_60"]), d(&medico["total"])),
        (dec!(-350), dec!(300), dec!(-50))
    );

    for bad in [
        json!([{"invoice_id": foreign, "amount": "1"}]),
        json!([{"invoice_id": x, "amount": "200.01"}]),
        json!([{"invoice_id": x, "amount": "0"}]),
    ] {
        app.fails("POST", &apply, Some(json!({"allocations": bad})), 422, "VALIDATION_FAILED").await;
    }
    let part = json!({"allocations": [{"invoice_id": y, "amount": "100"}]});
    let (_, r) = app.call("POST", &apply, Some("apply-key-1"), Some(part.clone())).await;
    assert_eq!((d(&r["applied"]), d(&r["available"])), (dec!(100), dec!(450)));
    let (_, again) = app.call("POST", &apply, Some("apply-key-1"), Some(part.clone())).await;
    assert_eq!(r, again);
    let elsewhere = format!("/customers/{other}/apply-advance");
    let (status, _) = app.call("POST", &elsewhere, Some("apply-key-1"), Some(part)).await;
    assert_eq!(status, 409);
    assert_eq!(available(&shop, c).await, dec!(450));

    // 300 is left of the note; the receipt is newer and gives the last 50.
    app.fails("POST", "/payments", Some(pay("out", c, "450.01")), 422, "VALIDATION_FAILED").await;
    let mut refund = pay("out", c, "350");
    refund["id"] = json!(Uuid::now_v7());
    let paid = app.post("/payments", refund.clone()).await;
    assert_eq!(app.post("/payments", refund).await, paid);
    assert!(paid["payment_no"].as_str().unwrap().starts_with("PAY/"));
    let find =
        app.get(&format!("/payments?party_id={c}&q={}", receipt["payment_no"].as_str().unwrap())).await;
    assert_eq!(d(&find["items"][0]["allocated"]), dec!(50));
    assert_eq!(shop.balance("1000", None).await, dec!(150) - dec!(350));
    assert_eq!(shop.balance("2000", None).await, dec!(0));

    let r = app.post(&apply, json!({"allocations": null})).await;
    assert_eq!((d(&r["applied"]), d(&r["available"])), (dec!(100), dec!(0)));
    let due = async |i: Uuid| d(&app.get(&format!("/invoices/{i}")).await["amount_due"]);
    assert_eq!((due(x).await + due(y).await, due(foreign).await), (dec!(300), dec!(100)));
    assert_eq!(d(&app.post(&apply, json!({})).await["applied"]), dec!(0));
    assert_aging_matches_ledger(&shop).await;

    let mr = app.as_role("Medical Representative").await;
    mr.fails("GET", &format!("/customers/{c}/advance"), None, 403, "FORBIDDEN").await;
    mr.fails("POST", "/payments", Some(pay("out", c, "1")), 403, "FORBIDDEN").await;
    app.as_role("Cashier").await.fails("POST", &apply, Some(json!({})), 403, "FORBIDDEN").await;
    let ghost = format!("/customers/{}/advance", Uuid::now_v7());
    app.fails("GET", &ghost, None, 404, "NOT_FOUND").await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_return_partly_settles_and_partly_becomes_advance(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "12", "33.33", false).await;
    shop.stock(a, None, "100", "10").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    // 233.31 + 14.00 + 14.00, rounded to 261
    let inv = shop.invoiced(c, vec![line(a, "7")]).await;
    app.post("/payments", pay("in", c, "100")).await;
    app.post(&format!("/customers/{c}/apply-advance"), json!({})).await;
    let back = json!({"reason": "wrong", "items": [{"invoice_item_id": inv["items"][0]["id"], "quantity": "7", "restock": true}]});
    let note = app.post(&format!("/invoices/{}/returns", id(&inv["id"])), back).await;
    assert_eq!(
        (d(&note["grand_total"]), d(&note["settled_on_invoice"]), d(&note["round_off"])),
        (dec!(261), dec!(161), dec!(-0.31))
    );
    let shown = app.get(&format!("/invoices/{}", id(&inv["id"]))).await;
    assert_eq!(shown["credit_notes"][0], note);
    assert_eq!(available(&shop, c).await, dec!(100));
    assert_aging_matches_ledger(&shop).await;
    app.post("/payments", pay("out", c, "100")).await;
    assert_eq!(shop.balance("1100", Some(c)).await, dec!(0));
    assert!(assert_aging_matches_ledger(&shop).await.is_empty());
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_uses_never_exceed_the_advance(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "100", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    shop.invoiced(c, vec![line(a, "2")]).await;
    for amount in ["60", "60", "80"] {
        app.post("/payments", pay("in", c, amount)).await;
    }
    let mut jobs = vec![];
    for n in 0..8 {
        let app = app.clone();
        jobs.push(tokio::spawn(async move {
            let (path, body) = match n % 2 {
                0 => ("/payments".to_owned(), pay("out", c, "70")),
                _ => (format!("/customers/{c}/apply-advance"), json!({"allocations": null})),
            };
            app.call("POST", &path, None, Some(body)).await
        }));
    }
    let (mut refunded, mut applied) = (dec!(0), dec!(0));
    for j in jobs {
        let (status, v) = j.await.unwrap();
        match status.as_u16() {
            201 => refunded += d(&v["amount"]),
            200 => applied += d(&v["applied"]),
            other => assert_eq!((other, &v["error"]["code"]), (422, &json!("VALIDATION_FAILED")), "{v}"),
        }
    }
    let left = available(&shop, c).await;
    assert!(left >= dec!(0));
    assert_eq!(refunded + applied + left, dec!(200));
    assert_aging_matches_ledger(&shop).await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
