mod common;
mod sales_support;
use businessos_domain::numbering::document_no;
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;
use sales_support::{Shop, d, id, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn sale(items: Vec<Value>, tenders: &[(&str, &str)]) -> Value {
    let tenders: Vec<_> = tenders.iter().map(|(m, a)| json!({"method": m, "amount": a})).collect();
    json!({"id": Uuid::now_v7(), "items": items, "tenders": tenders})
}
fn priced(variant: Uuid, qty: &str, price: &str) -> Value {
    json!({"variant_id": variant, "quantity": qty, "unit_price": price, "price_includes_tax": true})
}
/// Noon in India on the day the till printed the bill.
fn bill(mut sale: Value, device: &Value, serial: i64, day: &str, total: &str) -> Value {
    let date: NaiveDate = day.parse().unwrap();
    sale["offline"] = json!({"device_id": device["id"], "billed_at": format!("{day}T06:30:00Z"), "grand_total": total,
        "invoice_no": document_no(device["code"].as_str().unwrap(), date, serial)});
    sale
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn counter_sale_with_split_tender(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Balm", "18", "118", true).await;
    shop.stock(a, Some(("S", "2090-01-01")), "2", "60").await;
    shop.stock(a, Some(("L", "2091-01-01")), "5", "70").await;
    let cashier = shop.app.as_role("Cashier").await;
    // Discounts are part of pos.sell.
    let item = json!({"variant_id": a, "quantity": "3", "discount_percent": "10"});
    let quote = json!({"channel": "pos", "customer_id": shop.walk_in().await, "items": [item]});
    assert_eq!(d(&cashier.post("/orders/quote", quote).await["totals"]["grand_total"]), dec!(319));
    let body = sale(vec![item], &[("cash", "119"), ("upi", "200")]);
    let r = cashier.post("/pos/sales", body.clone()).await;
    assert_eq!(cashier.post("/pos/sales", body).await, r);
    let inv = &r["invoice"];
    // 354 - 35.40 = 318.60 incl. 18%
    let t = &inv["totals"];
    assert_eq!(
        (d(&t["taxable_total"]), d(&t["cgst_total"]), d(&t["round_off"])),
        (dec!(270), dec!(24.30), dec!(0.40))
    );
    assert_eq!((d(&t["grand_total"]), d(&inv["amount_due"])), (dec!(319), dec!(0)));
    assert!(inv["invoice_no"].as_str().unwrap().starts_with("POS/"));
    assert_eq!((inv["payment_status"].as_str(), inv["items"].as_array().unwrap().len()), (Some("paid"), 2));
    assert_eq!(r["warnings"], json!([]));
    let o = shop.app.get(&format!("/orders/{}", id(&r["order_id"]))).await;
    assert_eq!((o["status"].as_str(), o["channel"].as_str()), (Some("delivered"), Some("pos")));
    for (account, want) in [
        ("1000", dec!(119)),
        ("1010", dec!(200)),
        ("1100", dec!(0)),
        ("5000", dec!(190)),
        ("4000", dec!(-270)),
    ] {
        assert_eq!(shop.balance(account, None).await, want, "{account}");
    }
    assert_eq!(shop.on_hand(a).await, (dec!(4), dec!(0)));
    assert_eq!(shop.count("SELECT count(*) FROM payments").await, 2);

    let owners = shop.app.post("/pos/sales", sale(vec![line(a, "1")], &[("card", "118")])).await;
    assert_eq!(cashier.get("/invoices").await["total"], 1);
    cashier.get(&format!("/invoices/{}", id(&inv["id"]))).await;
    cashier
        .fails("GET", &format!("/invoices/{}", id(&owners["invoice"]["id"])), None, 404, "NOT_FOUND")
        .await;
    cashier.fails("GET", "/credit-notes", None, 403, "FORBIDDEN").await;
    let mr = shop.app.as_role("Medical Representative").await;
    mr.fails("POST", "/pos/sales", Some(sale(vec![line(a, "1")], &[("card", "118")])), 403, "FORBIDDEN")
        .await;
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn counter_sale_refusals_and_credit(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Balm", "0", "100", true).await;
    shop.stock(a, None, "10", "60").await;
    let c = shop.customer("Clinic", "27", Some("150"), 10).await;
    let cashier = app.as_role("Cashier").await;
    let to = |customer: Uuid, mut s: Value| {
        s["customer_id"] = json!(customer);
        s
    };
    let two = || vec![line(a, "2")];
    let fails = async |body: Value, status: u16, code: &str| {
        cashier.fails("POST", "/pos/sales", Some(body), status, code).await;
    };
    fails(sale(two(), &[("cash", "199")]), 409, "CREDIT_LIMIT_EXCEEDED").await;
    fails(sale(two(), &[]), 409, "CREDIT_LIMIT_EXCEEDED").await;
    fails(sale(two(), &[("cash", "201")]), 422, "VALIDATION_FAILED").await;
    fails(sale(two(), &[("cash", "0"), ("upi", "200")]), 422, "VALIDATION_FAILED").await;
    fails(sale(vec![line(a, "6"), line(a, "5")], &[("cash", "1100")]), 409, "INSUFFICIENT_STOCK").await;
    fails(sale(vec![priced(a, "2", "90")], &[("cash", "180")]), 403, "FORBIDDEN").await;
    fails(to(c, sale(two(), &[("cash", "49")])), 409, "CREDIT_LIMIT_EXCEEDED").await;
    let r = cashier.post("/pos/sales", to(c, sale(two(), &[("cash", "50")]))).await;
    let inv = &r["invoice"];
    // Goods handed over at the counter are an intra-state supply.
    assert_eq!(
        (inv["place_of_supply"].as_str(), inv["payment_status"].as_str()),
        (Some("24"), Some("partial"))
    );
    assert_eq!(d(&inv["amount_due"]), dec!(150));
    fails(to(c, sale(vec![line(a, "1")], &[("cash", "99")])), 409, "CREDIT_LIMIT_EXCEEDED").await;
    shop.sql("UPDATE parties SET status = 'blocked' WHERE id = $1", c).await;
    fails(to(c, sale(two(), &[("cash", "200")])), 409, "CUSTOMER_NOT_APPROVED").await;

    // A returned bill leaves the walk-in account in advance; that is not credit for the next stranger.
    let paid = app.post("/pos/sales", sale(two(), &[("cash", "200")])).await;
    let back = json!({"reason": "unopened", "items": [{"invoice_item_id": paid["invoice"]["items"][0]["id"], "quantity": "2", "restock": true}]});
    app.post(&format!("/invoices/{}/returns", id(&paid["invoice"]["id"])), back).await;
    fails(sale(two(), &[("cash", "100")]), 409, "CREDIT_LIMIT_EXCEEDED").await;

    shop.sql("UPDATE product_variants SET is_active = false WHERE id = $1", a).await;
    fails(sale(two(), &[("cash", "200")]), 422, "VALIDATION_FAILED").await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_counter_sales_never_oversell(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Balm", "0", "100", true).await;
    shop.stock(a, None, "3", "60").await;
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..6 {
        let app = shop.app.clone();
        tasks.spawn(async move {
            app.call("POST", "/pos/sales", None, Some(sale(vec![line(a, "1")], &[("cash", "100")])))
                .await
                .0
                .as_u16()
        });
    }
    let mut codes = tasks.join_all().await;
    codes.sort();
    assert_eq!(codes, [201, 201, 201, 409, 409, 409]);
    assert_eq!(shop.on_hand(a).await.0, dec!(0));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn offline_bills_are_booked_as_printed(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Balm", "18", "118", true).await;
    shop.stock(a, None, "1", "60").await;
    let cashier = app.as_role("Cashier").await;
    let till =
        cashier.post("/sync/devices", json!({"name": "Counter 1", "warehouse_id": shop.warehouse})).await;
    assert_eq!((till["code"].as_str(), till["last_invoice_serial"].as_i64()), (Some("P01"), Some(0)));
    // The bills are months old, which takes more than a cashier.
    let old = bill(sale(vec![priced(a, "3", "100")], &[("cash", "300")]), &till, 7, "2026-03-31", "300");
    cashier.fails("POST", "/pos/sales", Some(old), 422, "VALIDATION_FAILED").await;
    let post = async |b: Value| app.post("/pos/sales", b).await;
    let fails = async |b: Value, status: u16, code: &str| {
        app.fails("POST", "/pos/sales", Some(b), status, code).await;
    };

    // Older price, more than is in stock, last day of an earlier fiscal year.
    let r = post(bill(sale(vec![priced(a, "3", "100")], &[("cash", "300")]), &till, 7, "2026-03-31", "300"))
        .await;
    let inv = &r["invoice"];
    assert_eq!(inv["invoice_no"], "P01/25-26/000007");
    assert_eq!(
        (inv["invoice_date"].as_str(), d(&inv["totals"]["grand_total"])),
        (Some("2026-03-31"), dec!(300))
    );
    let warnings = r["warnings"].to_string();
    assert_eq!(r["warnings"].as_array().unwrap().len(), 2, "{warnings}");
    assert!(warnings.contains("current price is 118") && warnings.contains("sold 2 more"), "{warnings}");
    assert_eq!(shop.on_hand(a).await.0, dec!(-2));
    let mut tx = shop.tx().await;
    let dates: Vec<NaiveDate> = sqlx::query_scalar(
        "SELECT DISTINCT entry_date FROM journal_entries WHERE ref_type <> 'opening_stock'",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(dates, ["2026-03-31".parse::<NaiveDate>().unwrap()]);
    drop(tx);

    let one = || sale(vec![priced(a, "1", "118")], &[("upi", "118")]);
    let r = post(bill(one(), &till, 1, "2026-06-01", "118")).await;
    assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    fails(bill(one(), &till, 1, "2026-06-01", "118"), 409, "DUPLICATE").await;
    fails(bill(one(), &till, 2, "2026-06-01", "117"), 422, "VALIDATION_FAILED").await;
    let mut wrong_year = bill(one(), &till, 2, "2026-06-01", "118");
    wrong_year["offline"]["invoice_no"] = json!("P01/25-26/000002");
    fails(wrong_year, 422, "VALIDATION_FAILED").await;
    let mut wrong_series = bill(one(), &till, 2, "2026-06-01", "118");
    wrong_series["offline"]["invoice_no"] = json!("INV/26-27/000002");
    fails(wrong_series, 422, "VALIDATION_FAILED").await;
    fails(
        bill(one(), &json!({"id": Uuid::now_v7(), "code": "P01"}), 2, "2026-06-01", "118"),
        404,
        "NOT_FOUND",
    )
    .await;
    fails(
        bill(sale(vec![line(a, "1")], &[("upi", "118")]), &till, 2, "2026-06-01", "118"),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    fails(
        bill(sale(vec![priced(a, "1", "118")], &[("upi", "100")]), &till, 2, "2026-06-01", "118"),
        409,
        "CREDIT_LIMIT_EXCEEDED",
    )
    .await;

    // The rate changed since the bill was printed: 118 at 12 % is 105.36 + 6.32 + 6.32.
    let mut old_rate = bill(one(), &till, 3, "2026-06-01", "118");
    old_rate["items"][0]["gst_rate"] = json!("12");
    let r = post(old_rate.clone()).await;
    let item = &r["invoice"]["items"][0];
    assert_eq!(
        (d(&item["gst_rate"]), d(&item["taxable"]), d(&item["cgst"])),
        (dec!(12), dec!(105.36), dec!(6.32))
    );
    assert!(r["warnings"].to_string().contains("billed with 12% GST, current rate is 18%"), "{r}");
    let mut same = bill(one(), &till, 4, "2026-06-01", "118");
    same["items"][0]["gst_rate"] = json!("18.00");
    assert_eq!(post(same).await["warnings"].as_array().unwrap().len(), 1, "only the stock warning");
    for rate in ["-1", "101", "12.0001"] {
        let mut bad = bill(one(), &till, 6, "2026-06-01", "118");
        bad["items"][0]["gst_rate"] = json!(rate);
        fails(bad, 422, "VALIDATION_FAILED").await;
    }
    old_rate["id"] = json!(Uuid::now_v7());
    old_rate.as_object_mut().unwrap().remove("offline");
    let e = app.fails("POST", "/pos/sales", Some(old_rate.clone()), 422, "VALIDATION_FAILED").await;
    assert!(e["error"]["fields"]["items[0].gst_rate"].is_string(), "{e}");
    let customer = shop.customer("Clinic", "24", None, 0).await;
    let order = sales_support::order(customer, vec![old_rate["items"][0].clone()]);
    for path in ["/orders", "/orders/quote"] {
        app.fails("POST", path, Some(order.clone()), 422, "VALIDATION_FAILED").await;
    }

    // Master data that changed after the sale does not undo it.
    shop.sql("UPDATE product_variants SET is_active = false WHERE id = $1", a).await;
    let r = post(bill(one(), &till, 5, "2026-06-01", "118")).await;
    assert!(r["warnings"].to_string().contains("no longer active"), "{r}");
    shop.sql("UPDATE product_variants SET is_active = true WHERE id = $1", a).await;

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let serial = 42;
    let mut now = bill(one(), &till, serial, &today, "118");
    now["offline"]["billed_at"] = json!(Utc::now());
    let local: NaiveDate = {
        let mut tx = shop.tx().await;
        businessos_server::kernel::today(&mut tx).await.unwrap()
    };
    now["offline"]["invoice_no"] = json!(document_no("P01", local, serial));
    post(now).await;
    assert_eq!(cashier.get("/sync/devices").await[0]["last_invoice_serial"], 42);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
