//! QA: amounts, dates and tax rules at their edges.
mod common;
mod sales_support;

use businessos_domain::gst::round2;
use common::{TestApp, gstin};
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d, id, line, order};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Extreme and malformed numbers in every place that takes one: an answer, never a crash.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn extreme_numbers_never_crash(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    shop.stock(v, None, "1000", "10").await;
    let c = shop.customer("C1", "24", None, 0).await;
    let list = shop
        .app
        .post("/price-lists", json!({"name": "L", "prices_include_tax": false, "is_active": true}))
        .await;
    let s = shop
        .app
        .post("/suppliers", json!({"name": "S", "state_code": "24", "gstin": gstin("24"), "credit_days": 0}))
        .await;
    let numbers = [
        "0",
        "-1",
        "-0.01",
        "0.0001",
        "0.001",
        "99.9999",
        "1e5",
        "1E-3",
        "NaN",
        "Infinity",
        "",
        " 1",
        "1,000",
        "0x10",
        "999999999999",
        "9999999999999",
        "99999999999999.99",
        "999999999999999999",
        "79228162514264337593543950335",
        "7.9228162514264337593543950335",
        "0.0000000000000000000000000001",
        "1e28",
        "1e400",
    ];
    let day = "2026-04-02";
    let mut bad = vec![];
    for n in numbers {
        for n in [json!(n), n.parse::<f64>().ok().filter(|f| f.is_finite()).map_or(Value::Null, |f| json!(f))]
        {
            for (path, body) in [
                ("/orders/quote", order(c, vec![json!({"variant_id": v, "quantity": n})])),
                ("/orders/quote", order(c, vec![json!({"variant_id": v, "quantity": "1", "unit_price": n})])),
                (
                    "/orders/quote",
                    order(
                        c,
                        vec![
                            json!({"variant_id": v, "quantity": "999999999", "unit_price": n, "price_includes_tax": true}),
                        ],
                    ),
                ),
                (
                    "/orders/quote",
                    order(c, vec![json!({"variant_id": v, "quantity": "1", "discount_percent": n})]),
                ),
                (
                    "/orders",
                    order(c, vec![json!({"variant_id": v, "quantity": n, "unit_price": "99999999999"})]),
                ),
                (
                    "/payments",
                    json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": n}),
                ),
                (
                    "/stock/adjustments",
                    json!({"warehouse_id": shop.warehouse, "opening": false, "reason": "x",
                    "lines": [{"variant_id": v, "quantity": n, "unit_cost": "1"}]}),
                ),
                (
                    "/stock/adjustments",
                    json!({"warehouse_id": shop.warehouse, "opening": false, "reason": "x",
                    "lines": [{"variant_id": v, "quantity": "1", "unit_cost": n}]}),
                ),
                (
                    "/goods-receipts",
                    json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": Uuid::now_v7(),
                    "supplier_invoice_date": day, "items": [{"variant_id": v, "quantity": n, "unit_cost": n}]}),
                ),
                (
                    "/purchase-orders",
                    json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse,
                    "items": [{"variant_id": v, "quantity": n, "unit_cost": n}]}),
                ),
                (
                    "/pos/sales",
                    json!({"id": Uuid::now_v7(), "items": [{"variant_id": v, "quantity": n}],
                    "tenders": [{"method": "cash", "amount": n}]}),
                ),
                (
                    "/products",
                    json!({"name": "P", "gst_rate": n, "unit": "pcs", "track_batches": false, "is_active": true,
                    "variants": [{"sku": Uuid::now_v7(), "name": "", "sale_price": n, "sale_price_includes_tax": false,
                        "purchase_price": n, "reorder_level": n, "is_active": true}]}),
                ),
            ] {
                let (status, got) = shop.app.call("POST", path, None, Some(body)).await;
                if status.is_server_error() {
                    bad.push(format!("{path} with {n}: {status} {got}"));
                }
            }
            let (status, got) = shop
                .app
                .call(
                    "PUT",
                    &format!("/price-lists/{}/items", list["id"].as_str().unwrap()),
                    None,
                    Some(json!({"items": [{"variant_id": v, "min_qty": n, "price": n}]})),
                )
                .await;
            if status.is_server_error() {
                bad.push(format!("price list with {n}: {status} {got}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// The tax of each line, worked out by hand from the Act rather than with the code under test.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn gst_follows_the_rules(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let home = shop.customer("HOME", "24", None, 0).await;
    let away = shop.customer("AWAY", "27", None, 0).await;
    // rate, price, incl., qty, discount %, taxable, tax (whole)
    for (n, (rate, price, incl, qty, disc, taxable, tax)) in [
        ("0", "10.00", false, "3", "0", "30.00", "0"),
        ("5", "99.99", false, "1", "0", "99.99", "5.00"),
        ("12", "112.00", true, "1", "0", "100.00", "12.00"),
        ("18", "100.00", true, "3", "0", "254.24", "45.76"),
        ("18", "0.01", false, "1", "0", "0.01", "0"),
        ("28", "1234.5678", false, "7", "12.5", "7561.73", "2117.28"),
        ("0.25", "50000", false, "1", "0", "50000.00", "125.00"),
        ("3", "33333.33", false, "1", "0", "33333.33", "1000.00"),
        ("40", "10", false, "1", "100", "0", "0"),
        ("12", "1", false, "0.001", "0", "0.00", "0"),
    ]
    .into_iter()
    .enumerate()
    {
        let v = shop.product(&format!("P{n}"), rate, price, incl).await;
        let item = json!({"variant_id": v, "quantity": qty, "discount_percent": disc});
        for (customer, intra) in [(home, true), (away, false)] {
            let q = shop.app.post("/orders/quote", order(customer, vec![item.clone()])).await;
            let l = &q["lines"][0];
            let (cgst, sgst, igst) = (d(&l["cgst"]), d(&l["sgst"]), d(&l["igst"]));
            let what = format!("rate {rate} price {price} intra {intra}: {l}");
            let near = |a: Decimal, b: &str| (a - b.parse::<Decimal>().unwrap()).abs() <= dec!(0.01);
            assert!(near(d(&l["taxable"]), taxable), "{what}");
            assert!(near(cgst + sgst + igst, tax), "{what}");
            // Central and state tax are equal halves; never both kinds on one line.
            assert_eq!(cgst, sgst, "{what}");
            assert!(if intra { igst.is_zero() } else { cgst.is_zero() }, "{what}");
            assert_eq!(d(&l["line_total"]), d(&l["taxable"]) + cgst + sgst + igst, "{what}");
            if incl {
                assert!(
                    (d(&l["line_total"])
                        - round2(price.parse::<Decimal>().unwrap() * qty.parse::<Decimal>().unwrap()))
                    .abs()
                        <= dec!(0.01),
                    "{what}"
                );
            }
            // Section 170: the document is rounded to the rupee.
            let t = &q["totals"];
            assert!(d(&t["grand_total"]).fract().is_zero() && d(&t["round_off"]).abs() <= dec!(0.5), "{t}");
        }
    }
}

/// Returned piece by piece, an invoice comes back to exactly zero, whatever it had been rounded to.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn piecemeal_returns_add_up(pool: PgPool) {
    let shop = Shop::new(pool).await;
    for (n, (price, incl, disc)) in
        [("0.35", false, "0"), ("33.33", true, "7.5"), ("99.999", false, "1.125"), ("10", false, "100")]
            .into_iter()
            .enumerate()
    {
        let v = shop.product(&format!("P{n}"), "18", price, incl).await;
        shop.stock(v, None, "100", "3.3333").await;
        let c = shop.customer(&format!("C{n}"), if n % 2 == 0 { "24" } else { "27" }, None, 0).await;
        let inv =
            shop.invoiced(c, vec![json!({"variant_id": v, "quantity": "7", "discount_percent": disc})]).await;
        let total = d(&inv["totals"]["grand_total"]);
        let paid = (total / dec!(3)).round_dp(2);
        if paid > Decimal::ZERO {
            shop.app.post("/payments", json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "upi", "amount": paid})).await;
        }
        let mut sums = [Decimal::ZERO; 5];
        for qty in ["0.333", "1.667", "2", "0.001", "2.999"] {
            let note = shop.app.post(&format!("/invoices/{}/returns", inv["id"].as_str().unwrap()),
                json!({"reason": "r", "items": [{"invoice_item_id": inv["items"][0]["id"], "quantity": qty, "restock": true}]})).await;
            for (sum, f) in sums.iter_mut().zip([
                "taxable_total",
                "cgst_total",
                "sgst_total",
                "igst_total",
                "grand_total",
            ]) {
                *sum += d(&note[f]);
                assert!(d(&note[f]) >= Decimal::ZERO, "{f} of {note}");
            }
        }
        for (sum, f) in
            sums.iter().zip(["taxable_total", "cgst_total", "sgst_total", "igst_total", "grand_total"])
        {
            assert_eq!(*sum, d(&inv["totals"][f]), "{f}");
        }
        assert_eq!(shop.balance("1100", Some(c)).await, -paid);
        let left = d(&shop.app.get(&format!("/customers/{c}/advance")).await["available"]);
        assert_eq!(left, paid, "what was paid is the customer's again");
        if left > Decimal::ZERO {
            shop.app.post("/payments", json!({"id": Uuid::now_v7(), "direction": "out", "party_id": c, "method": "upi", "amount": left})).await;
        }
        assert_eq!(shop.balance("1100", Some(c)).await, Decimal::ZERO);
        shop.app.assert_books_consistent().await;
        shop.app.assert_stock_value_booked().await;
    }
    assert_eq!(
        shop.balance("2100", None).await
            + shop.balance("2101", None).await
            + shop.balance("2102", None).await,
        Decimal::ZERO
    );
}

async fn till(app: &TestApp) -> Value {
    app.post("/sync/devices", json!({"name": "Till"})).await
}
fn bill(device: &Value, no: &str, at: &str, items: Value, total: &str) -> Value {
    json!({"id": Uuid::now_v7(), "items": items, "tenders": [{"method": "cash", "amount": total}],
        "offline": {"device_id": device["id"], "invoice_no": no, "billed_at": at, "grand_total": total}})
}

/// The fiscal year of a bill turns at midnight in India, not in UTC.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn fiscal_year_turns_at_indian_midnight(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    shop.stock(v, None, "10", "5").await;
    let t = till(&shop.app).await;
    let code = t["code"].as_str().unwrap();
    let items = json!([{"variant_id": v, "quantity": "1", "unit_price": "10", "price_includes_tax": false, "gst_rate": "0"}]);
    for (at, year, date) in
        [("2026-03-31T18:29:59Z", "25-26", "2026-03-31"), ("2026-03-31T18:30:00Z", "26-27", "2026-04-01")]
    {
        let wrong = if year == "25-26" { "26-27" } else { "25-26" };
        let body = bill(&t, &format!("{code}/{wrong}/000001"), at, items.clone(), "10");
        shop.app.fails("POST", "/pos/sales", Some(body), 422, "VALIDATION_FAILED").await;
        let got = shop
            .app
            .post("/pos/sales", bill(&t, &format!("{code}/{year}/000001"), at, items.clone(), "10"))
            .await;
        assert_eq!(got["invoice"]["invoice_date"], date);
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-02: receipts can be posted into any past year; there is no lock date.
async fn field_staff_cannot_post_into_a_closed_year(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let c = shop.customer("C1", "24", None, 0).await;
    let mr = shop.app.as_role("Medical Representative").await;
    let body = json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "500", "paid_at": "2019-05-01T00:00:00Z"});
    let (status, v) = mr.call("POST", "/payments", None, Some(body)).await;
    let old = shop.app.get("/accounting/trial-balance?as_of=2020-03-31").await;
    assert!(status.is_client_error(), "{status} {v}\ntrial balance of 2019-20 now: {old}");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-03: `offline` on POST /pos/sales lets any cashier bill at any price, tax rate and date.
async fn cashiers_cannot_choose_price_and_tax(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "1000", false).await;
    let cashier = shop.app.as_role("Cashier").await;
    let t = till(&cashier).await;
    let items = json!([{"variant_id": v, "quantity": "5", "unit_price": "1", "price_includes_tax": false, "gst_rate": "0"}]);
    let body = bill(
        &t,
        &format!("{}/19-20/000001", t["code"].as_str().unwrap()),
        "2019-05-01T06:00:00Z",
        items,
        "5",
    );
    let (status, got) = cashier.call("POST", "/pos/sales", None, Some(body)).await;
    let audited =
        shop.count("SELECT count(*) FROM audit_log WHERE details::text ILIKE '%current price%'").await;
    assert!(
        status.is_client_error() || audited > 0,
        "sold 5 x 1000 + 18% for {} on {} and nothing in the audit log says so",
        got["invoice"]["totals"]["grand_total"],
        got["invoice"]["invoice_date"]
    );
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-04: one bill with serial 999999 uses up a till's number series for the year.
async fn one_bill_cannot_exhaust_a_tills_numbers(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "10", false).await;
    let t = till(&shop.app).await;
    // Another cashier, not the one working at this till.
    let other = shop.app.as_role("Cashier").await;
    let items = json!([{"variant_id": v, "quantity": "1", "unit_price": "10", "price_includes_tax": false, "gst_rate": "0"}]);
    let no = format!("{}/26-27/999999", t["code"].as_str().unwrap());
    let (status, _) = other
        .call("POST", "/pos/sales", None, Some(bill(&t, &no, "2026-06-01T06:00:00Z", items, "10")))
        .await;
    let mut tx = shop.tx().await;
    let last: i64 =
        sqlx::query_scalar("SELECT coalesce(max(last_no), 0) FROM document_sequences WHERE series = $1")
            .bind(t["code"].as_str().unwrap())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert!(status.is_client_error() || last < 999_999, "the till can never print another bill this year");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// QA-05, fixed by decision 14: an organization without a GSTIN charged GST.
async fn unregistered_sellers_collect_no_gst(pool: PgPool) {
    let shop = Shop::new(pool).await;
    set_gstin(&shop.app, None).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let got = shop
        .app
        .post(
            "/pos/sales",
            json!({"id": Uuid::now_v7(), "items": [line(v, "1")],
        "tenders": [{"method": "cash", "amount": "100"}]}),
        )
        .await;
    let i = &got["invoice"];
    assert!(i["seller"]["gstin"].is_null());
    assert_eq!(
        d(&i["totals"]["cgst_total"]) + d(&i["totals"]["sgst_total"]),
        Decimal::ZERO,
        "CGST Act s. 32: {}",
        i["totals"]
    );
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-06: supplier invoice numbers are unique forever instead of per fiscal year.
async fn suppliers_restart_their_numbers_every_year(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    let s = shop.app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    let receipt = |no: &str, day: &str| {
        json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": no,
        "supplier_invoice_date": day, "items": [{"variant_id": v, "quantity": "1", "unit_cost": "10"}]})
    };
    shop.app.post("/goods-receipts", receipt("INV-1", "2026-03-20")).await;
    shop.app.fails("POST", "/goods-receipts", Some(receipt("INV-1", "2026-03-20")), 409, "DUPLICATE").await;
    let (other_case, _) =
        shop.app.call("POST", "/goods-receipts", None, Some(receipt("inv-1", "2026-03-20"))).await;
    let (next_year, v) =
        shop.app.call("POST", "/goods-receipts", None, Some(receipt("INV-1", "2026-04-20"))).await;
    assert_eq!((other_case.as_u16(), next_year.as_u16()), (409, 201), "{v}");
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-07: goods received after an oversold offline bill leave the inventory account wrong for good.
async fn covering_negative_stock_keeps_the_inventory_account(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "20", false).await;
    let t = till(&shop.app).await;
    let items = json!([{"variant_id": v, "quantity": "5", "unit_price": "20", "price_includes_tax": false, "gst_rate": "0"}]);
    shop.app
        .post(
            "/pos/sales",
            bill(
                &t,
                &format!("{}/26-27/000001", t["code"].as_str().unwrap()),
                "2026-06-01T06:00:00Z",
                items,
                "100",
            ),
        )
        .await;
    let s = shop.app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    shop.app.post("/goods-receipts", json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": "1",
        "supplier_invoice_date": "2026-06-02", "items": [{"variant_id": v, "quantity": "10", "unit_cost": "12"}]})).await;
    let value = d(&shop.app.get("/stock").await["items"][0]["stock_value"]);
    let (account, cogs) = (shop.balance("1200", None).await, shop.balance("5000", None).await);
    assert_eq!(value, dec!(60), "5 left at 12");
    assert_eq!((account, cogs), (dec!(60), dec!(60)), "inventory account and cost of the 5 sold");
}

/// A zero-value invoice (free samples) is neither open nor overdue, and can be returned.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn free_goods(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let c = shop.customer("C1", "24", Some("0"), 0).await;
    let inv =
        shop.invoiced(c, vec![json!({"variant_id": v, "quantity": "2", "discount_percent": "100"})]).await;
    assert_eq!(inv["payment_status"], "paid", "{inv}");
    let sale = shop
        .app
        .post(
            "/pos/sales",
            json!({"id": Uuid::now_v7(), "tenders": [],
        "items": [{"variant_id": v, "quantity": "1", "discount_percent": "100"}]}),
        )
        .await;
    assert_eq!(sale["invoice"]["payment_status"], "paid");
    assert!(shop.app.get("/reports/receivables-aging").await.as_array().unwrap().is_empty());
    let r = shop
        .app
        .post(
            &format!("/invoices/{}/returns", id(&inv["id"])),
            json!({"reason": "r",
        "items": [{"invoice_item_id": inv["items"][0]["id"], "quantity": "2", "restock": true}]}),
        )
        .await;
    assert_eq!(d(&r["grand_total"]), Decimal::ZERO);
    assert_eq!(shop.on_hand(v).await.0, dec!(9));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

async fn set_gstin(app: &TestApp, gstin: Option<String>) {
    let mut o = app.get("/organization").await;
    let keep = ["name", "legal_name", "gstin", "state_code", "address", "phone", "email"];
    o.as_object_mut().unwrap().retain(|k, _| keep.contains(&k.as_str()));
    o["gstin"] = json!(gstin);
    app.put("/organization", o).await;
}

fn tax(document: &Value) -> Decimal {
    let t = if document["totals"].is_object() { &document["totals"] } else { document };
    d(&t["cgst_total"]) + d(&t["sgst_total"]) + d(&t["igst_total"])
}

/// An invoice either has a GSTIN and the tax, or neither; refusing to issue it is fine too.
async fn registration_changes_before_the_invoice(pool: PgPool, registered_first: bool, approve_first: bool) {
    let shop = Shop::new(pool).await;
    let now = |on: bool| on.then(|| gstin("24"));
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let c = shop.customer("C", "24", None, 0).await;
    set_gstin(&shop.app, now(registered_first)).await;
    let o = shop.order(c, vec![line(v, "1")]).await;
    let order = id(&o["id"]);
    assert_eq!(tax(&o), if registered_first { dec!(18) } else { dec!(0) });
    if approve_first {
        shop.app.post(&format!("/orders/{order}/approve"), json!({})).await;
        set_gstin(&shop.app, now(!registered_first)).await;
    } else {
        set_gstin(&shop.app, now(!registered_first)).await;
        let path = format!("/orders/{order}/approve");
        if shop.app.call("POST", &path, None, Some(json!({}))).await.0.is_client_error() {
            return;
        }
    }
    let (status, i) = shop.app.call("POST", &format!("/orders/{order}/invoice"), None, Some(json!({}))).await;
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
    let right = if registered_first { dec!(0) } else { dec!(18) };
    assert!(
        status.is_client_error() || tax(&i) == right,
        "invoice with seller GSTIN {} and {} GST",
        i["seller"]["gstin"],
        tax(&i)
    );
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-10: GST on an invoice without a GSTIN when the registration ends after the order.
async fn gstin_removed_before_the_invoice(pool: PgPool) {
    registration_changes_before_the_invoice(pool, true, true).await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-10: the same before the approval.
async fn gstin_removed_before_the_approval(pool: PgPool) {
    registration_changes_before_the_invoice(pool, true, false).await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
/// Was defect QA-10: a registered seller issues an invoice for taxable goods without any GST.
async fn gstin_added_before_the_invoice(pool: PgPool) {
    registration_changes_before_the_invoice(pool, false, true).await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn returns_reverse_what_was_charged(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let c = shop.customer("C", "24", None, 0).await;
    let taxed = shop.invoiced(c, vec![line(v, "3")]).await;
    set_gstin(&shop.app, None).await;
    let untaxed = shop.invoiced(c, vec![line(v, "3")]).await;
    assert_eq!((tax(&taxed), tax(&untaxed)), (dec!(54), dec!(0)));
    let back = async |i: &Value, qty: &str| {
        let body = json!({"reason": "x", "items": [{"invoice_item_id": i["items"][0]["id"], "quantity": qty, "restock": true}]});
        shop.app.post(&format!("/invoices/{}/returns", id(&i["id"])), body).await
    };
    back(&taxed, "1").await;
    back(&untaxed, "1").await;
    set_gstin(&shop.app, Some(gstin("24"))).await;
    back(&taxed, "2").await;
    back(&untaxed, "2").await;
    // Everything came back: no tax, no debt, all goods.
    for account in ["1100", "2100", "2101", "2102", "5000"] {
        assert_eq!(shop.balance(account, None).await, dec!(0), "{account}");
    }
    assert_eq!(shop.on_hand(v).await.0, dec!(10));
    let gst = shop.app.get("/reports/gst-summary").await;
    assert_eq!(d(&gst["output_tax"]), dec!(0), "{gst}");
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn purchases_before_and_after_a_registration(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "200", false).await;
    let s = shop
        .app
        .post("/suppliers", json!({"name": "S", "state_code": "24", "gstin": gstin("24"), "credit_days": 0}))
        .await;
    let buy = async |no: &str, qty: &str, cost: &str| {
        let body = json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": no,
            "supplier_invoice_date": "2026-06-01", "items": [{"variant_id": v, "quantity": qty, "unit_cost": cost}]});
        shop.app.post("/goods-receipts", body).await;
    };
    let input = async || {
        let mut sum = dec!(0);
        for account in ["1300", "1301", "1302"] {
            sum += shop.balance(account, None).await;
        }
        sum
    };
    set_gstin(&shop.app, None).await;
    buy("1", "10", "100").await;
    assert_eq!((input().await, shop.balance("1200", None).await), (dec!(0), dec!(1180)));
    set_gstin(&shop.app, Some(gstin("24"))).await;
    buy("2", "10", "100").await;
    assert_eq!((input().await, shop.balance("1200", None).await), (dec!(180), dec!(2180)));
    let gst = shop.app.get("/reports/gst-summary").await;
    assert_eq!(d(&gst["input_tax"]), dec!(180), "{gst}");
    assert_eq!(shop.on_hand(v).await.0, dec!(20));
    // An amount that does not divide keeps account and stock value within a rounding of each other.
    set_gstin(&shop.app, None).await;
    buy("3", "7", "3.33").await;
    let c = shop.customer("C", "24", None, 0).await;
    shop.invoiced(c, vec![line(v, "27")]).await;
    assert!(shop.balance("1200", None).await.abs() <= dec!(0.02), "left without any goods");
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// A bill printed before the change was learned stands as printed and is marked.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn printed_bills_around_a_registration_change(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "18", "100", false).await;
    shop.stock(v, None, "10", "5").await;
    let till = shop.app.post("/sync/devices", json!({"name": "T"})).await;
    for (n, registered, rate, total) in [(1, false, "18", "118"), (2, true, "0", "100")] {
        set_gstin(&shop.app, registered.then(|| gstin("24"))).await;
        let bill = json!({"id": Uuid::now_v7(), "tenders": [{"method": "cash", "amount": total}],
            "items": [{"variant_id": v, "quantity": "1", "unit_price": "100", "price_includes_tax": false,
                "gst_rate": rate}],
            "offline": {"device_id": till["id"], "billed_at": "2026-06-01T06:30:00Z", "grand_total": total,
                "invoice_no": format!("{}/26-27/{n:06}", till["code"].as_str().unwrap())}});
        let r = shop.app.post("/pos/sales", bill).await;
        assert!(r["warnings"].to_string().contains("GST"), "{r}");
        assert_eq!(d(&r["invoice"]["totals"]["grand_total"]), d(&json!(total)));
    }
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// Covering a shortfall in parts, at a different cost, and across a return keeps account and stock in step.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn shortfalls_covered_in_parts(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "0", "20", false).await;
    shop.stock(v, None, "2", "10").await;
    let t = till(&shop.app).await;
    let items = json!([{"variant_id": v, "quantity": "7", "unit_price": "20", "price_includes_tax": false, "gst_rate": "0"}]);
    let no = format!("{}/26-27/000001", t["code"].as_str().unwrap());
    let sale = shop.app.post("/pos/sales", bill(&t, &no, "2026-06-01T06:00:00Z", items, "140")).await;
    let s = shop.app.post("/suppliers", json!({"name": "S", "state_code": "24", "credit_days": 0})).await;
    for (n, qty, cost, cogs) in [("1", "3", "12", dec!(80)), ("2", "10", "11", dec!(78))] {
        shop.app.post("/goods-receipts", json!({"supplier_id": s["id"], "warehouse_id": shop.warehouse, "supplier_invoice_no": n,
            "supplier_invoice_date": "2026-06-02", "items": [{"variant_id": v, "quantity": qty, "unit_cost": cost}]})).await;
        // 2 at 10 were in stock; the other 5 are valued at the latest cost until they are covered.
        assert_eq!(shop.balance("5000", None).await, cogs, "after receipt {n}");
        shop.app.assert_books_consistent().await;
        shop.app.assert_stock_value_booked().await;
    }
    assert_eq!((shop.on_hand(v).await.0, shop.balance("1200", None).await), (dec!(8), dec!(88)));
    let i = &sale["invoice"];
    shop.app
        .post(
            &format!("/invoices/{}/returns", id(&i["id"])),
            json!({"reason": "x", "items": [{"invoice_item_id": i["items"][0]["id"], "quantity": "1", "restock": true}]}),
        )
        .await;
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_closed_period_stays_closed(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let c = shop.customer("C1", "24", None, 0).await;
    let pay = |day: &str| {
        json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "5",
        "paid_at": format!("{day}T06:00:00Z")})
    };
    let app = &shop.app;
    app.post("/payments", pay("2026-03-31")).await;
    let path = "/accounting/closed-period";
    assert_eq!(app.get(path).await["closed_until"], Value::Null);
    app.fails("PUT", path, Some(json!({"closed_until": "2099-01-01"})), 422, "VALIDATION_FAILED").await;
    app.put(path, json!({"closed_until": "2026-03-31"})).await;
    app.fails("POST", "/payments", Some(pay("2026-03-31")), 409, "PERIOD_CLOSED").await;
    app.post("/payments", pay("2026-04-01")).await;
    app.put(path, json!({"closed_until": null})).await;
    app.post("/payments", pay("2026-03-31")).await;
    assert_eq!(shop.count("SELECT count(*) FROM audit_log WHERE action = 'books.closed'").await, 2);
    assert_eq!(shop.balance("1000", None).await, dec!(15));
}
