//! A shop with a supplier and tills whose printed bills may take stock below zero.
#![allow(dead_code)]
use std::sync::atomic::{AtomicI64, Ordering};

use axum::http::StatusCode;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    common::{self, TestApp},
    sales_support::{Shop, d, id},
};

pub struct Desk {
    pub shop: Shop,
    pub till: Value,
    pub supplier: Value,
    pub other: Uuid,
    pub serial: AtomicI64,
}

/// xorshift, repeatable.
pub struct Dice(pub u64);
impl Dice {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

pub fn env(n: &str, default: u64) -> u64 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

impl Desk {
    pub async fn new(pool: PgPool) -> Self {
        let shop = Shop::new(pool).await;
        let till = shop.app.post("/sync/devices", json!({"name": "Till"})).await;
        let s = json!({"name": "S", "state_code": "24", "gstin": common::gstin("24"), "credit_days": 0});
        let supplier = shop.app.post("/suppliers", s).await["id"].clone();
        let w =
            json!({"code": "W2", "name": "Two", "state_code": "24", "is_default": false, "is_active": true});
        let other = id(&shop.app.post("/warehouses", w).await["id"]);
        Self { shop, till, supplier, other, serial: AtomicI64::new(0) }
    }
    pub fn app(&self) -> &TestApp {
        &self.shop.app
    }
    pub async fn tracked(&self, name: &str, gst: &str, price: &str, incl: bool) -> Uuid {
        let v = self.shop.product(name, gst, price, incl).await;
        self.shop
            .sql("UPDATE products SET track_batches = true WHERE id = (SELECT product_id FROM product_variants WHERE id = $1)", v)
            .await;
        v
    }
    pub async fn local_date(&self, at: DateTime<Utc>) -> NaiveDate {
        let mut tx = self.shop.tx().await;
        sqlx::query_scalar("SELECT ($1 AT TIME ZONE timezone)::date FROM organizations")
            .bind(at)
            .fetch_one(&mut *tx)
            .await
            .unwrap()
    }
    /// An offline bill with a price, paid in cash.
    pub async fn bill(&self, warehouse: Uuid, mut items: Vec<Value>, days_ago: i64) -> (StatusCode, Value) {
        let at = Utc::now() - Duration::days(days_ago);
        let day = self.local_date(at).await;
        let quote = json!({"channel": "pos", "customer_id": self.shop.walk_in().await, "warehouse_id": warehouse, "items": items});
        let q = self.app().post("/orders/quote", quote).await;
        for (i, l) in items.iter_mut().zip(q["lines"].as_array().unwrap()) {
            for f in ["unit_price", "price_includes_tax", "gst_rate"] {
                i[f] = l[f].clone();
            }
        }
        let total = q["totals"]["grand_total"].clone();
        let tenders =
            if d(&total).is_zero() { json!([]) } else { json!([{"method": "cash", "amount": total}]) };
        let serial = self.serial.fetch_add(1, Ordering::SeqCst) + 1;
        let no = businessos_domain::numbering::document_no(self.till["code"].as_str().unwrap(), day, serial);
        let body = json!({"id": Uuid::now_v7(), "warehouse_id": warehouse, "tenders": tenders, "items": items,
            "offline": {"device_id": self.till["id"], "invoice_no": no, "billed_at": at, "grand_total": total}});
        self.app().call("POST", "/pos/sales", None, Some(body)).await
    }
    pub async fn sell(&self, variant: Uuid, qty: &str) -> Value {
        let (status, v) =
            self.bill(self.shop.warehouse, vec![json!({"variant_id": variant, "quantity": qty})], 0).await;
        assert_eq!(status, 201, "{v}");
        v["invoice"].clone()
    }
    pub fn receipt(&self, warehouse: Uuid, items: Vec<Value>, day: NaiveDate) -> Value {
        json!({"supplier_id": self.supplier, "warehouse_id": warehouse, "supplier_invoice_no": Uuid::now_v7().simple().to_string(),
            "supplier_invoice_date": day, "items": items})
    }
    pub async fn receive(&self, variant: Uuid, batch: Option<&str>, qty: &str, cost: &str) {
        let day = self.local_date(Utc::now()).await;
        let item = json!({"variant_id": variant, "batch": batch.map(batch_json), "quantity": qty, "unit_cost": cost});
        self.app().post("/goods-receipts", self.receipt(self.shop.warehouse, vec![item], day)).await;
    }
    pub async fn give_back(&self, invoice: &Value, line: usize, qty: Decimal) -> Value {
        let path = format!("/invoices/{}/returns", invoice["id"].as_str().unwrap());
        let items =
            json!([{"invoice_item_id": invoice["items"][line]["id"], "quantity": qty, "restock": true}]);
        self.app().post(&path, json!({"reason": "x", "items": items})).await
    }
    /// (inventory account, cost of goods)
    pub async fn books(&self) -> (Decimal, Decimal) {
        (self.shop.balance("1200", None).await, self.shop.balance("5000", None).await)
    }
    /// Gross profit of a period according to the ledger and to the dashboard (at most 10 products).
    pub async fn profits(&self, from: NaiveDate, to: NaiveDate) -> (Decimal, Decimal) {
        let ledger = sqlx::query_scalar(
            "SELECT coalesce(sum(l.credit - l.debit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
             JOIN accounts a ON a.id = l.account_id WHERE a.code IN ('4000', '4100', '5000') AND e.entry_date BETWEEN $1 AND $2",
        )
        .bind(from)
        .bind(to)
        .fetch_one(&mut *self.shop.tx().await)
        .await
        .unwrap();
        let dash = self.app().get(&format!("/reports/dashboard?from={from}&to={to}")).await;
        let shown = dash["top_products"].as_array().unwrap().iter().map(|p| d(&p["gross_profit"])).sum();
        (ledger, shown)
    }
}

pub fn batch_json(no: &str) -> Value {
    json!({"batch_no": no, "expiry_date": "2030-01-31"})
}

/// What is owed equals the balances below zero, and cost of goods equals what the goods still sold really cost.
const EARLY_SALES_WRONG: &str = "SELECT
  (SELECT count(*) FROM (SELECT warehouse_id, variant_id, least(on_hand, 0) AS q, CASE WHEN on_hand < 0 THEN value ELSE 0 END AS c
      FROM stock_balances WHERE batch_id IS NULL) b
    FULL JOIN (SELECT warehouse_id, variant_id, sum(open_quantity) AS q, sum(open_cost) AS c FROM stock_shortfalls GROUP BY 1, 2) o
      USING (warehouse_id, variant_id)
    WHERE coalesce(b.q, 0) + coalesce(o.q, 0) <> 0 OR coalesce(b.c, 0) + coalesce(o.c, 0) <> 0)
+ (SELECT count(*) FROM (SELECT
      (SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l JOIN accounts a ON a.id = l.account_id WHERE a.code = '5000')
    - (SELECT coalesce(sum(cost), 0) FROM invoice_items WHERE shortfall_id IS NULL)
    - (SELECT coalesce(sum(open_cost + known_cost), 0) FROM stock_shortfalls)
    + (SELECT coalesce(sum(c.cost), 0) FROM credit_note_items c JOIN invoice_items t ON t.id = c.invoice_item_id WHERE t.shortfall_id IS NULL)
      AS wrong) x WHERE wrong <> 0)";

impl Desk {
    pub async fn assert_early_sales_costed(&self) {
        assert_eq!(self.shop.count(EARLY_SALES_WRONG).await, 0, "cost of goods sold before they arrived");
    }
}
