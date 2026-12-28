//! QA: long random sequences by several clients at once, then every number must still agree.
//! QA_OPS (operations per client), QA_CLIENTS and QA_SEED make longer or repeated runs.
mod common;
mod sales_support;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use common::TestApp;
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d, id, line, order};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// xorshift: repeatable, and no wish for anything better here.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn amount(&mut self, max: usize) -> String {
        format!("{}.{:02}", self.below(max), 1 + self.below(99))
    }
    fn pick<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        (!of.is_empty()).then(|| of[self.below(of.len())].clone())
    }
}

#[derive(Default)]
struct Shared {
    orders: Vec<Uuid>,
    invoices: Vec<Value>,
    outcomes: BTreeMap<String, u32>,
    broken: Vec<String>,
}

struct Setup {
    customers: Vec<Uuid>,
    /// (variant, batch-tracked)
    variants: Vec<(Uuid, bool)>,
    warehouses: Vec<Uuid>,
    supplier: Value,
}

async fn client(app: TestApp, w: Arc<Setup>, shared: Arc<Mutex<Shared>>, seed: u64, ops: u64) {
    let mut dice = Dice(seed | 1);
    let mut last: Option<(String, String, Value)> = None;
    for _ in 0..ops {
        let (o, inv) = {
            let s = shared.lock().unwrap();
            (dice.pick(&s.orders), dice.pick(&s.invoices))
        };
        let customer = dice.pick(&w.customers).unwrap();
        let warehouse = w.warehouses[dice.below(4) / 3];
        let mut lines = vec![];
        for _ in 0..1 + dice.below(4) {
            let qty = ["1", "2", "3.5", "0.333", "7", "12.125"][dice.below(6)];
            let mut l = line(w.variants[dice.below(w.variants.len())].0, qty);
            l["discount_percent"] = json!(["0", "0", "5", "12.5", "33.333"][dice.below(5)]);
            lines.push(l);
        }
        let batch = |dice: &mut Dice, tracked: bool| match tracked {
            true => json!({"batch_no": format!("B{}", dice.below(4)), "expiry_date": "2028-01-31"}),
            false => Value::Null,
        };
        let kind = dice.below(20);
        let (name, path, body): (&str, String, Value) = match kind {
            0..=3 => {
                let mut b = order(customer, lines);
                (b["id"], b["warehouse_id"]) = (json!(Uuid::now_v7()), json!(warehouse));
                ("order", "/orders".into(), b)
            }
            4..=6 if o.is_some() => ("approve", format!("/orders/{}/approve", o.unwrap()), json!({})),
            7..=9 if o.is_some() => ("invoice", format!("/orders/{}/invoice", o.unwrap()), json!({})),
            10 if o.is_some() => ("cancel", format!("/orders/{}/cancel", o.unwrap()), json!({"reason": "x"})),
            11 if o.is_some() => {
                ("dispatch", format!("/orders/{}/dispatch", o.unwrap()), json!({"carrier": "x"}))
            }
            12 | 13 if inv.is_some() => {
                let inv = inv.unwrap();
                let items = inv["items"].as_array().unwrap();
                let mut back = vec![];
                for i in items.iter().take(1 + dice.below(items.len())) {
                    let whole = d(&i["quantity"]);
                    let qty = if dice.below(2) == 0 { whole } else { (whole / dec!(3)).round_dp(3) };
                    back.push(
                        json!({"invoice_item_id": i["id"], "quantity": qty, "restock": dice.below(3) > 0}),
                    );
                }
                (
                    "return",
                    format!("/invoices/{}/returns", inv["id"].as_str().unwrap()),
                    json!({"reason": "x", "items": back}),
                )
            }
            14 | 15 => {
                let mut b = json!({"id": Uuid::now_v7(), "direction": if dice.below(4) == 0 { "out" } else { "in" },
                    "party_id": customer, "method": (["cash", "upi"][dice.below(2)]), "amount": dice.amount(3000)});
                if dice.below(3) == 0 {
                    b["allocations"] = json!([]);
                }
                ("payment", "/payments".into(), b)
            }
            16 => ("advance", format!("/customers/{customer}/apply-advance"), json!({})),
            17 => {
                let q = app.post("/orders/quote", json!({"channel": "pos", "customer_id": customer, "warehouse_id": warehouse, "items": lines})).await;
                let total = d(&q["totals"]["grand_total"]);
                let cash = if dice.below(3) == 0 { (total / dec!(2)).round_dp(2) } else { total };
                let tenders: Vec<_> = [cash]
                    .iter()
                    .filter(|c| **c > Decimal::ZERO)
                    .map(|c| json!({"method": "cash", "amount": c}))
                    .collect();
                (
                    "pos",
                    "/pos/sales".into(),
                    json!({"id": Uuid::now_v7(), "customer_id": customer, "warehouse_id": warehouse, "items": lines, "tenders": tenders}),
                )
            }
            18 => {
                let mut items = vec![];
                for (v, tracked) in &w.variants {
                    if dice.below(2) == 0 {
                        items.push(json!({"variant_id": v, "batch": batch(&mut dice, *tracked), "quantity": (["40", "7.125", "60"][dice.below(3)]), "unit_cost": dice.amount(90)}));
                    }
                }
                (
                    "receipt",
                    "/goods-receipts".into(),
                    json!({"supplier_id": w.supplier, "warehouse_id": warehouse,
                    "supplier_invoice_no": Uuid::now_v7().simple().to_string()[..20], "supplier_invoice_date": "2026-05-01", "items": items}),
                )
            }
            _ => {
                let (v, tracked) = w.variants[dice.below(w.variants.len())];
                if tracked || dice.below(2) == 0 {
                    let other = w.warehouses[(warehouse == w.warehouses[0]) as usize];
                    if tracked {
                        (
                            "adjust",
                            "/stock/adjustments".into(),
                            json!({"warehouse_id": warehouse, "opening": false, "reason": "count",
                            "lines": [{"variant_id": v, "batch": batch(&mut dice, true), "quantity": "3", "unit_cost": dice.amount(90)}]}),
                        )
                    } else {
                        (
                            "transfer",
                            "/stock/transfers".into(),
                            json!({"from_warehouse_id": warehouse, "to_warehouse_id": other,
                            "lines": [{"variant_id": v, "quantity": "2.5"}]}),
                        )
                    }
                } else {
                    (
                        "adjust",
                        "/stock/adjustments".into(),
                        json!({"warehouse_id": warehouse, "opening": false, "reason": "count",
                        "lines": [{"variant_id": v, "quantity": (["-1.5", "2"][dice.below(2)])}]}),
                    )
                }
            }
        };
        let key = Uuid::now_v7().to_string();
        let (status, v) = app.call("POST", &path, Some(&key), Some(body.clone())).await;
        let code = v["error"]["code"].as_str().unwrap_or("");
        {
            let mut s = shared.lock().unwrap();
            *s.outcomes.entry(format!("{name} {} {code}", status.as_u16())).or_default() += 1;
            if status.is_server_error() {
                s.broken.push(format!("{path}: {status} {v} for {body}"));
            }
            if status.is_success() {
                match name {
                    "order" => s.orders.push(id(&v["id"])),
                    "invoice" => s.invoices.push(v.clone()),
                    "pos" => s.invoices.push(v["invoice"].clone()),
                    _ => {}
                }
                last = Some((path, key, body));
            }
        }
        // A client that lost the answer asks again.
        if dice.below(6) == 0
            && let Some((path, key, body)) = &last
        {
            let (status, again) = app.call("POST", path, Some(key), Some(body.clone())).await;
            if !status.is_success() && !(status == 409 && path.starts_with("/orders/")) {
                shared.lock().unwrap().broken.push(format!("replay of {path}: {status} {again}"));
            }
        }
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn books_agree_after_random_parallel_work(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let mut variants = vec![];
    for (n, (rate, price, incl, tracked)) in [
        ("12", "101.35", false, true),
        ("18", "49.99", true, false),
        ("0", "7.77", false, false),
        ("5", "333.333", false, true),
    ]
    .into_iter()
    .enumerate()
    {
        let p = app.post("/products", json!({"name": format!("P{n}"), "hsn_code": "3004", "gst_rate": rate, "unit": "pcs", "track_batches": tracked, "is_active": true,
            "variants": [{"sku": format!("S{n}"), "name": "", "sale_price": price, "sale_price_includes_tax": incl, "purchase_price": "31.4159", "reorder_level": "0", "is_active": true}]})).await;
        variants.push((id(&p["variants"][0]["id"]), tracked));
    }
    let other = app
        .post(
            "/warehouses",
            json!({"code": "W2", "name": "Two", "state_code": "24", "is_default": false, "is_active": true}),
        )
        .await;
    let supplier = app
        .post(
            "/suppliers",
            json!({"name": "S", "state_code": "27", "gstin": common::gstin("27"), "credit_days": 0}),
        )
        .await;
    let setup = Setup {
        customers: vec![
            shop.customer("HOME", "24", None, 0).await,
            shop.customer("AWAY", "27", None, 30).await,
            shop.customer("TIGHT", "24", Some("5000"), 0).await,
        ],
        variants,
        warehouses: vec![shop.warehouse, id(&other["id"])],
        supplier: supplier["id"].clone(),
    };
    for w in &setup.warehouses {
        for (v, tracked) in &setup.variants {
            let batch =
                if *tracked { json!({"batch_no": "B0", "expiry_date": "2028-01-31"}) } else { Value::Null };
            app.post(
                "/stock/adjustments",
                json!({"warehouse_id": w, "opening": true, "reason": "opening",
                "lines": [{"variant_id": v, "batch": batch, "quantity": "150", "unit_cost": "31.4159"}]}),
            )
            .await;
        }
    }
    let (setup, shared) = (Arc::new(setup), Arc::new(Mutex::new(Shared::default())));
    let seed = env("QA_SEED", 20261228);
    let clients = (0..env("QA_CLIENTS", 6))
        .map(|n| {
            tokio::spawn(client(
                app.clone(),
                setup.clone(),
                shared.clone(),
                seed.wrapping_mul(2654435761 + n * 97),
                env("QA_OPS", 60),
            ))
        })
        .collect::<Vec<_>>();
    for c in clients {
        c.await.unwrap();
    }
    let s = std::mem::take(&mut *shared.lock().unwrap());
    println!("seed {seed}: {:#?}", s.outcomes);
    assert!(s.broken.is_empty(), "{:#?}", s.broken);
    for what in [
        "approve 200",
        "invoice 201",
        "return 201",
        "payment 201",
        "advance 200",
        "pos 201",
        "receipt 201",
        "transfer 201",
    ] {
        assert!(
            s.outcomes.keys().any(|k| k.starts_with(what)),
            "never happened: {what} in {:?}",
            s.outcomes.keys()
        );
    }

    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
    let tb = app.get("/accounting/trial-balance").await;
    let sum = |f: &str| tb["rows"].as_array().unwrap().iter().map(|r| d(&r[f])).sum::<Decimal>();
    assert_eq!(sum("debit"), sum("credit"), "trial balance");
    let account = |code: &str| {
        let r = tb["rows"].as_array().unwrap().iter().find(|r| r["code"] == code).unwrap();
        d(&r["debit"]) - d(&r["credit"])
    };
    // Each customer owes the open invoices less the unused advance; aging nets the two as well.
    let aging = app.get("/reports/receivables-aging").await;
    let mut owed = Decimal::ZERO;
    for c in &setup.customers {
        let mut tx = shop.tx().await;
        let due: Decimal = sqlx::query_scalar(
            "SELECT coalesce(sum(grand_total - amount_settled), 0) FROM invoices WHERE customer_id = $1",
        )
        .bind(c)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        drop(tx);
        let advance = d(&app.get(&format!("/customers/{c}/advance")).await["available"]);
        let customer = app.get(&format!("/customers/{c}")).await;
        assert_eq!(shop.balance("1100", Some(*c)).await, due - advance, "{}", customer["name"]);
        assert_eq!(d(&customer["outstanding"]), due - advance);
        let ledger = app.get(&format!("/customers/{c}/ledger")).await;
        assert_eq!(d(&ledger["closing_balance"]), due - advance, "{}", customer["name"]);
        owed += due - advance;
        let row = aging.as_array().unwrap().iter().find(|r| r["customer_id"] == json!(c));
        assert_eq!(
            row.map_or(Decimal::ZERO, |r| d(&r["total"])),
            due - advance,
            "aging of {}",
            customer["name"]
        );
    }
    assert_eq!(account("1100"), owed);
    // GST returns read the documents, the trial balance the ledger.
    let gst = app.get("/reports/gst-summary?from=2026-04-01&to=2027-12-31").await;
    assert_eq!(d(&gst["output_tax"]), -(account("2100") + account("2101") + account("2102")));
    assert_eq!(d(&gst["input_tax"]), account("1300") + account("1301") + account("1302"));

    // The inventory account is exact to the paisa per document, stock value to four decimals per unit.
    let mut tx = shop.tx().await;
    let (value, movements, units): (Decimal, i64, Decimal) = sqlx::query_as(
        "SELECT (SELECT coalesce(sum(on_hand * avg_cost), 0) FROM stock_balances), count(*),
                coalesce(sum(abs(quantity)), 0) FROM stock_movements",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let drift = account("1200") - value;
    let bound = Decimal::from(movements) * dec!(0.005) + units * dec!(0.00005);
    println!(
        "inventory account {} stock value {value:.4} drift {drift:.4} after {movements} movements (rounding allows {bound:.2})",
        account("1200")
    );
    assert!(drift.abs() <= bound, "inventory account and stock differ by {drift}, rounding explains {bound}");
}

/// The same request sent five times at once takes effect once.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn simultaneous_duplicates_take_effect_once(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    shop.stock(v, None, "1000", "10").await;
    let c = shop.customer("C1", "24", None, 0).await;
    let approved = shop.approved(c, vec![line(v, "1")]).await;
    let mut o = order(c, vec![line(v, "1")]);
    o["id"] = json!(Uuid::now_v7());
    for (path, body, count) in [
        ("/orders".to_owned(), o, "SELECT count(*) FROM sales_orders"),
        (
            "/payments".into(),
            json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "7", "allocations": []}),
            "SELECT count(*) FROM payments",
        ),
        (
            "/pos/sales".into(),
            json!({"id": Uuid::now_v7(), "items": [line(v, "1")], "tenders": [{"method": "cash", "amount": "112"}]}),
            "SELECT count(*) FROM invoices",
        ),
        (
            "/stock/adjustments".into(),
            json!({"warehouse_id": shop.warehouse, "opening": true, "reason": "x",
            "lines": [{"variant_id": v, "quantity": "1", "unit_cost": "1"}]}),
            "SELECT count(*) FROM stock_movements WHERE ref_type = 'opening_stock'",
        ),
        (format!("/orders/{approved}/invoice"), json!({}), "SELECT count(*) FROM invoices"),
        (
            "/visits".into(),
            json!({"id": Uuid::now_v7(), "customer_id": c, "visited_at": "2026-05-01T00:00:00Z", "purpose": "x"}),
            "SELECT count(*) FROM visits",
        ),
    ] {
        let before = shop.count(count).await;
        let key = Uuid::now_v7().to_string();
        let all: Vec<_> = (0..5)
            .map(|_| {
                let (app, path, key, body) = (shop.app.clone(), path.clone(), key.clone(), body.clone());
                tokio::spawn(async move { app.call("POST", &path, Some(&key), Some(body)).await })
            })
            .collect();
        let mut answers = vec![];
        for a in all {
            answers.push(a.await.unwrap());
        }
        assert_eq!(shop.count(count).await, before + 1, "{path}: {answers:?}");
        let ok: Vec<_> = answers.iter().filter(|a| a.0.is_success()).collect();
        assert!(!ok.is_empty() && ok.iter().all(|a| a.1 == ok[0].1), "{path}: {answers:?}");
        assert!(answers.iter().all(|a| a.0.is_success() || a.0 == 409), "{path}: {answers:?}");
    }
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// A request abandoned halfway (client gone, 30 s limit) leaves nothing behind and no broken connection.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn abandoned_requests_roll_back(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    shop.stock(v, None, "100000", "10").await;
    let c = shop.customer("C1", "24", None, 0).await;
    for n in 0..60u64 {
        let mut o = order(c, vec![line(v, "1")]);
        o["id"] = json!(Uuid::now_v7());
        let sale = json!({"id": Uuid::now_v7(), "customer_id": c, "items": [line(v, "1")], "tenders": [{"method": "cash", "amount": "112"}]});
        let (path, body) = if n % 2 == 0 { ("/orders", o) } else { ("/pos/sales", sale) };
        let call = shop.app.call("POST", path, None, Some(body.clone()));
        let _ = tokio::time::timeout(std::time::Duration::from_micros(300 * n), call).await;
        if n % 10 == 9 {
            shop.app.post(path, body).await; // the retry works
        }
    }
    let gaps = shop.count(
        "SELECT count(*) FROM document_sequences q WHERE series IN ('ORD', 'POS', 'RCT') AND last_no <> (
           SELECT count(*) FROM (SELECT order_no AS no FROM sales_orders UNION ALL SELECT invoice_no FROM invoices
             UNION ALL SELECT payment_no FROM payments) d WHERE d.no LIKE q.series || '/' || q.fiscal_year || '/%')").await;
    assert_eq!(gaps, 0, "numbers were lost");
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}
