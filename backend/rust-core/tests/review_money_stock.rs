//! Second review of QA-07: what goods sold before they were received cost, and the inventory account.
mod common;
mod sales_support;

use chrono::NaiveDate;
use common::TestApp;
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Desk {
    shop: Shop,
    till: Value,
    supplier: Value,
    day: NaiveDate,
    serial: i64,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let shop = Shop::new(pool).await;
        let till = shop.app.post("/sync/devices", json!({"name": "Till"})).await;
        let s = json!({"name": "S", "state_code": "24", "gstin": common::gstin("24"), "credit_days": 0});
        let supplier = shop.app.post("/suppliers", s).await["id"].clone();
        let day = businessos_server::kernel::today(&mut shop.tx().await).await.unwrap();
        Self { shop, till, supplier, day, serial: 0 }
    }
    fn app(&self) -> &TestApp {
        &self.shop.app
    }
    /// An offline bill paid in cash; stock may go below zero.
    async fn sell(&mut self, warehouse: Uuid, variant: Uuid, qty: &str, price: &str) -> Value {
        self.serial += 1;
        let no = businessos_domain::numbering::document_no(
            self.till["code"].as_str().unwrap(),
            self.day,
            self.serial,
        );
        let exact = qty.parse::<Decimal>().unwrap() * price.parse::<Decimal>().unwrap();
        let total = exact.round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
        let tenders = if total.is_zero() { json!([]) } else { json!([{"method": "cash", "amount": total}]) };
        let body = json!({"id": Uuid::now_v7(), "warehouse_id": warehouse, "tenders": tenders,
            "items": [{"variant_id": variant, "quantity": qty, "unit_price": price, "price_includes_tax": false, "gst_rate": "0"}],
            "offline": {"device_id": self.till["id"], "invoice_no": no, "billed_at": chrono::Utc::now(), "grand_total": total}});
        self.app().post("/pos/sales", body).await["invoice"].clone()
    }
    async fn receive(&self, warehouse: Uuid, variant: Uuid, batch: Option<&str>, qty: &str, cost: &str) {
        let batch = batch.map(|b| json!({"batch_no": b, "expiry_date": "2030-01-31"}));
        let no = Uuid::now_v7().simple().to_string();
        let b = json!({"supplier_id": self.supplier, "warehouse_id": warehouse, "supplier_invoice_no": no,
            "supplier_invoice_date": self.day, "items": [{"variant_id": variant, "batch": batch, "quantity": qty, "unit_cost": cost}]});
        self.app().post("/goods-receipts", b).await;
    }
    async fn give_back(&self, invoice: &Value, line: usize, qty: Decimal) {
        let path = format!("/invoices/{}/returns", invoice["id"].as_str().unwrap());
        let line = &invoice["items"][line]["id"];
        let items = json!([{"invoice_item_id": line, "quantity": qty, "restock": true}]);
        self.app().post(&path, json!({"reason": "x", "items": items})).await;
    }
    /// (inventory account, cost of goods)
    async fn books(&self) -> (Decimal, Decimal) {
        (self.shop.balance("1200", None).await, self.shop.balance("5000", None).await)
    }
    async fn tracked(&self, name: &str) -> Uuid {
        let v = self.shop.product(name, "0", "20", false).await;
        self.shop
            .sql("UPDATE products SET track_batches = true WHERE id = (SELECT product_id FROM product_variants WHERE id = $1)", v)
            .await;
        v
    }
}

/// Difference between the account and the goods, and the most that rounding can explain: half a paisa per posting,
/// and half of the fourth decimal of the average cost for every piece that is valued with it.
async fn drift(shop: &Shop) -> (Decimal, Decimal, Decimal) {
    sqlx::query_as(
        "WITH m AS (SELECT quantity, sum(quantity) OVER (PARTITION BY warehouse_id, variant_id, batch_id ORDER BY created_at, id) AS after
                    FROM stock_movements)
         SELECT (SELECT coalesce(sum(l.debit-l.credit),0) FROM journal_lines l JOIN accounts a ON a.id=l.account_id WHERE a.code='1200')
                - (SELECT coalesce(sum(on_hand*avg_cost),0) FROM stock_balances),
                (SELECT coalesce(sum(CASE WHEN quantity > 0 THEN 0.01 + 0.00005 * (quantity + abs(after)) ELSE 0.005 END), 0) FROM m),
                (SELECT count(*) * (0.01 + 0.00005 * coalesce(sum(abs(quantity)),0)) FROM m)",
    )
    .fetch_one(&mut *shop.tx().await)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn partial_covers_by_hand(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.shop.product("A", "0", "20", false).await;
    k.sell(w, v, "5", "20").await;
    assert_eq!(k.books().await, (dec!(0), dec!(0)));
    // 3 of the 5 arrive at 10; the 2 still missing are now guessed at 10.
    k.receive(w, v, None, "3", "10").await;
    assert_eq!(k.books().await, (dec!(-20), dec!(50)));
    // The other 2 cost 13 and 2 stay: 3 x 10 + 2 x 13 = 56.
    k.receive(w, v, None, "4", "13").await;
    assert_eq!(k.books().await, (dec!(26), dec!(56)));
    // A guess that was too high is given back: 3 sold at 13, one of them missing and really 7.
    k.sell(w, v, "3", "20").await;
    assert_eq!(k.books().await, (dec!(-13), dec!(95)));
    k.receive(w, v, None, "1", "7").await;
    assert_eq!(k.books().await, (dec!(0), dec!(89)));
}

/// Random documents on goods that keep going below zero.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn random_documents_below_zero(pool: PgPool) {
    let env = |n: &str, d: u64| std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let mut x = env("QA_SEED", 7) | 1;
    let mut roll = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    let mut k = Desk::new(pool).await;
    let other = k
        .app()
        .post(
            "/warehouses",
            json!({"code": "W2", "name": "Two", "state_code": "24", "is_default": false, "is_active": true}),
        )
        .await;
    let warehouses = [k.shop.warehouse, other["id"].as_str().unwrap().parse().unwrap()];
    let plain = k.shop.product("A", "12", "20", false).await;
    let tracked = k.tracked("B").await;
    let mut invoices: Vec<(Value, Vec<Decimal>)> = vec![];
    let mut below = 0;
    for step in 0..env("QA_OPS", 250) {
        let w = warehouses[roll(2)];
        let (v, batch) = if roll(3) == 0 { (tracked, Some(["B1", "B2"][roll(2)])) } else { (plain, None) };
        let qty = ["1", "0.333", "2.125", "7", "12.5", "40"][roll(6)];
        let cost = ["0", "0.3349", "9.9999", "12.3457", "61.5", "7.77"][roll(6)];
        let kind = roll(12);
        match kind {
            0..=4 => {
                let i = k.sell(w, v, qty, "20").await;
                let left = i["items"].as_array().unwrap().iter().map(|l| d(&l["quantity"])).collect();
                invoices.push((i, left));
            }
            5 | 6 => k.receive(w, v, batch, qty, cost).await,
            7 if !invoices.is_empty() => {
                let n = roll(invoices.len());
                let line = roll(invoices[n].1.len());
                let left = invoices[n].1[line];
                let part = if roll(2) == 0 { left } else { (left / dec!(3)).round_dp(3) };
                if part > Decimal::ZERO {
                    let i = invoices[n].0.clone();
                    k.give_back(&i, line, part).await;
                    invoices[n].1[line] -= part;
                }
            }
            8 if batch.is_none() => {
                let to = if w == warehouses[0] { warehouses[1] } else { warehouses[0] };
                let b = json!({"from_warehouse_id": w, "to_warehouse_id": to, "lines": [{"variant_id": v, "quantity": qty}]});
                let (status, r) = k.app().call("POST", "/stock/transfers", None, Some(b)).await;
                assert!(status.is_success() || r["error"]["code"] == "INSUFFICIENT_STOCK", "{r}");
            }
            9 | 10 => {
                let b = batch.map(|b| json!({"batch_no": b, "expiry_date": "2030-01-31"}));
                let q = if kind == 9 { qty.to_owned() } else { format!("-{qty}") };
                let b = json!({"warehouse_id": w, "reason": "x", "opening": false, "lines": [{"variant_id": v, "batch": b, "quantity": q, "unit_cost": cost}]});
                let (status, r) = k.app().call("POST", "/stock/adjustments", None, Some(b)).await;
                assert!(status.is_success() || r["error"]["code"] == "INSUFFICIENT_STOCK", "{r}");
            }
            // The GSTIN comes and goes, and with it the input credit.
            11 => {
                let gstin = (roll(2) == 0).then(|| common::gstin("24"));
                k.app()
                    .put("/organization", json!({"name": "Test Pharma", "state_code": "24", "gstin": gstin}))
                    .await;
            }
            _ => {}
        }
        below += (k.shop.count("SELECT count(*) FROM stock_balances WHERE on_hand < 0").await > 0) as u32;
        let (off, justified, _) = drift(&k.shop).await;
        assert!(
            off.abs() <= justified,
            "step {step}, kind {kind}: off by {off}, rounding explains {justified}"
        );
    }
    let (off, justified, harness) = drift(&k.shop).await;
    println!(
        "below zero after {below} steps; off by {off}, justified {justified}, assert_stock_value_booked allows {harness}"
    );
    k.app().assert_books_consistent().await;
}

/// QA-07 for a batch-tracked product: 5 sold before 10 arrive at 12. The shortfall sits on the balance without a
/// batch, the receipt goes to the batch, so they never meet.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn batch_tracked_goods_sold_before_they_arrive(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.tracked("A").await;
    k.sell(w, v, "5", "20").await;
    k.receive(w, v, Some("B1"), "10", "12").await;
    assert_eq!(k.shop.on_hand(v).await.0, dec!(5));
    assert_eq!(k.books().await, (dec!(60), dec!(60)), "inventory account and cost of the 5 sold");
}

/// The manual way out for a batch-tracked product: bring the shortfall to zero at the batch's cost, take it from the batch.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_batch_tracked_shortfall_can_be_corrected_by_hand(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.tracked("A").await;
    k.sell(w, v, "5", "20").await;
    k.receive(w, v, Some("B1"), "10", "12").await;
    let lines = json!([{"variant_id": v, "quantity": "5", "unit_cost": "12"},
        {"variant_id": v, "batch": {"batch_no": "B1"}, "quantity": "-5"}]);
    let b = json!({"warehouse_id": w, "reason": "sold before it arrived", "opening": false, "lines": lines});
    k.app().post("/stock/adjustments", b).await;
    assert_eq!(k.books().await, (dec!(60), dec!(60)));
}

/// The dashboard promises gross profit "as in the journal".
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn dashboard_profit_includes_the_shortfall_cost(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.shop.product("A", "0", "20", false).await;
    k.sell(w, v, "5", "20").await;
    k.receive(w, v, None, "10", "12").await;
    let journal = -k.shop.balance("4000", None).await - k.books().await.1;
    let shown = d(&k.app().get("/reports/dashboard").await["top_products"][0]["gross_profit"]);
    assert_eq!(shown, journal, "dashboard and journal");
}

/// Sold at a guess of 0, really 12 each, then all 5 come back: nothing was sold, so nothing was the cost of it.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn returned_goods_come_back_at_their_real_cost(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.shop.product("A", "0", "20", false).await;
    let i = k.sell(w, v, "5", "20").await;
    k.receive(w, v, None, "10", "12").await;
    k.give_back(&i, 0, dec!(5)).await;
    assert_eq!(k.books().await, (dec!(120), dec!(0)), "10 on the shelf that cost 120, none sold");
}

/// Every sale rounds its cost to paise and nothing ever takes the difference out again.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn no_goods_means_no_inventory_value(pool: PgPool) {
    let mut k = Desk::new(pool).await;
    let w = k.shop.warehouse;
    let v = k.shop.product("Sachet", "0", "2", false).await;
    k.receive(w, v, None, "200", "1.125").await;
    for _ in 0..200 {
        k.sell(w, v, "1", "2").await;
    }
    assert_eq!(k.shop.on_hand(v).await.0, dec!(0));
    let (_, justified, harness) = drift(&k.shop).await;
    println!("rounding explains {justified}, assert_stock_value_booked allows {harness}");
    assert_eq!(k.books().await, (dec!(0), dec!(225)), "inventory account with an empty shelf");
}
