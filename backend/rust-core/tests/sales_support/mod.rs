//! Seeds an organization through SQL and the stock kernel, so these tests need no master data routes.
#![allow(dead_code)]
use businessos_contracts::inventory::MovementKind;
use businessos_domain::gst::round2;
use businessos_server::{
    auth::Session,
    db::{Db, Tx},
    kernel::{
        ledger::{Account, Entry, credit, debit, post},
        stock::{self, Source, StockKey},
        today,
    },
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::TestApp;

pub struct Shop {
    pub app: TestApp,
    pub db: Db,
    pub s: Session,
    pub warehouse: Uuid,
}

pub fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("not a decimal string: {v}")).parse().unwrap()
}
pub fn id(v: &Value) -> Uuid {
    v.as_str().unwrap_or_else(|| panic!("not an id: {v}")).parse().unwrap()
}
pub fn line(variant: Uuid, qty: &str) -> Value {
    json!({"variant_id": variant, "quantity": qty})
}

impl Shop {
    pub async fn new(pool: PgPool) -> Self {
        Self::over(TestApp::new(pool).await).await
    }
    pub async fn over(app: TestApp) -> Self {
        let db = Db::new(app.pool.clone());
        let s =
            Session { org_id: app.org, user_id: app.user, territory_id: None, permissions: vec!["*".into()] };
        let mut tx = db.tenant(app.org).await.unwrap();
        let warehouse = sqlx::query_scalar("SELECT id FROM warehouses").fetch_one(&mut *tx).await.unwrap();
        Self { app, db, s, warehouse }
    }
    pub async fn tx(&self) -> Tx {
        self.db.tenant(self.app.org).await.unwrap()
    }
    pub async fn product(&self, name: &str, gst: &str, price: &str, includes_tax: bool) -> Uuid {
        let (product, variant) = (Uuid::now_v7(), Uuid::now_v7());
        let mut tx = self.tx().await;
        sqlx::query("INSERT INTO products (id, organization_id, name, hsn_code, gst_rate) VALUES ($1,$2,$3,'3004',$4::numeric)")
            .bind(product).bind(self.app.org).bind(name).bind(gst).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO product_variants (id, organization_id, product_id, sku, sale_price, sale_price_includes_tax)
             VALUES ($1,$2,$3,$4,$5::numeric,$6)",
        )
        .bind(variant).bind(self.app.org).bind(product).bind(name).bind(price).bind(includes_tax)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        variant
    }
    /// Receives stock, into a batch when (number, expiry) is given.
    pub async fn stock(&self, variant: Uuid, batch: Option<(&str, &str)>, qty: &str, cost: &str) {
        let mut tx = self.tx().await;
        let batch_id = batch.map(|_| Uuid::now_v7());
        if let Some((no, expiry)) = batch {
            sqlx::query("INSERT INTO batches (id, organization_id, variant_id, batch_no, expiry_date) VALUES ($1,$2,$3,$4,$5::date)")
                .bind(batch_id).bind(self.app.org).bind(variant).bind(no).bind(expiry).execute(&mut *tx).await.unwrap();
        }
        let key = StockKey { warehouse_id: self.warehouse, variant_id: variant, batch_id };
        let src = Source {
            kind: MovementKind::Opening,
            ref_type: "opening_stock",
            ref_id: Uuid::now_v7(),
            reason: None,
        };
        let (qty, cost): (Decimal, Decimal) = (qty.parse().unwrap(), cost.parse().unwrap());
        let shortfall = stock::receive(&mut tx, &self.s, key, qty, round2(qty * cost), src).await.unwrap();
        assert!(shortfall.is_zero());
        let value = round2(qty * cost);
        let entry = Entry {
            date: today(&mut tx).await.unwrap(),
            ref_type: src.ref_type,
            ref_id: src.ref_id,
            narration: "Opening stock".into(),
            lines: vec![debit(Account::Inventory, value), credit(Account::OpeningEquity, value)],
        };
        post(&mut tx, &self.s, entry).await.unwrap();
        tx.commit().await.unwrap();
    }
    pub async fn customer(&self, name: &str, state: &str, limit: Option<&str>, days: i32) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.tx().await;
        sqlx::query(
            "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, state_code, credit_limit, credit_days, billing_address)
             VALUES ($1,$2,'customer','retailer',$3,$3,$4,$5::numeric,$6,'Shop 1')",
        )
        .bind(id).bind(self.app.org).bind(name).bind(state).bind(limit).bind(days)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }
    pub async fn sql(&self, sql: &'static str, id: Uuid) {
        let mut tx = self.tx().await;
        sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    pub async fn count(&self, sql: &'static str) -> i64 {
        let mut tx = self.tx().await;
        sqlx::query_scalar(sql).fetch_one(&mut *tx).await.unwrap()
    }
    /// (on hand, reserved) over all batches.
    pub async fn on_hand(&self, variant: Uuid) -> (Decimal, Decimal) {
        let mut tx = self.tx().await;
        sqlx::query_as("SELECT coalesce(sum(on_hand),0), coalesce(sum(reserved),0) FROM stock_balances WHERE variant_id = $1")
            .bind(variant).fetch_one(&mut *tx).await.unwrap()
    }
    /// Debit minus credit of an account, optionally of one party.
    pub async fn balance(&self, account: &str, party: Option<Uuid>) -> Decimal {
        let mut tx = self.tx().await;
        sqlx::query_scalar(
            "SELECT coalesce(sum(l.debit - l.credit),0) FROM journal_lines l JOIN accounts a ON a.id = l.account_id
             WHERE a.code = $1 AND ($2::uuid IS NULL OR l.party_id = $2)",
        )
        .bind(account).bind(party).fetch_one(&mut *tx).await.unwrap()
    }
    pub async fn walk_in(&self) -> Uuid {
        let mut tx = self.tx().await;
        sqlx::query_scalar("SELECT id FROM parties WHERE code = 'WALKIN'").fetch_one(&mut *tx).await.unwrap()
    }
    pub async fn order(&self, customer: Uuid, items: Vec<Value>) -> Value {
        self.app.post("/orders", order(customer, items)).await
    }
    pub async fn approved(&self, customer: Uuid, items: Vec<Value>) -> Uuid {
        let id = id(&self.order(customer, items).await["id"]);
        self.app.post(&format!("/orders/{id}/approve"), json!({})).await;
        id
    }
    pub async fn invoiced(&self, customer: Uuid, items: Vec<Value>) -> Value {
        let id = self.approved(customer, items).await;
        self.app.post(&format!("/orders/{id}/invoice"), json!({})).await
    }
}

pub fn order(customer: Uuid, items: Vec<Value>) -> Value {
    json!({"channel": "wholesale", "customer_id": customer, "items": items})
}
