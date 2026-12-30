//! Second review: migration 0007 on a database that has been in use since 0006.
mod common;

use businessos_server::db::{Db, MIGRATOR};
use common::{PASSWORD, TestApp, gstin, router, send};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn migrate(pool: &PgPool, versions: std::ops::RangeInclusive<i64>) -> sqlx::Result<()> {
    for m in MIGRATOR.iter().filter(|m| versions.contains(&m.version)) {
        let mut tx = pool.begin().await?;
        sqlx::raw_sql(m.sql.clone()).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Ok(())
}

struct Old {
    app: TestApp,
    warehouse: Uuid,
    customer: Uuid,
    supplier: Uuid,
    variant: Uuid,
}

/// An organization as migration 0006 left it, with 10 pieces of one product at 18 % GST.
async fn before_0007(pool: PgPool, with_gstin: bool) -> Old {
    migrate(&pool, 1..=6).await.unwrap();
    let body = json!({"organization_name": "Old", "state_code": "24", "gstin": with_gstin.then(|| gstin("24")),
        "full_name": "Owner", "email": "owner@example.com", "password": PASSWORD});
    let router = router(&pool);
    let req = axum::http::Request::post("/api/v1/auth/register").header("content-type", "application/json");
    let (status, _, v) = send(&router, req.body(body.to_string().into()).unwrap()).await;
    assert_eq!(status, 201, "{v}");
    let uuid = |v: &Value| v.as_str().unwrap().parse::<Uuid>().unwrap();
    let app = TestApp {
        router,
        pool: pool.clone(),
        token: v["access_token"].as_str().unwrap().into(),
        org: uuid(&v["me"]["organization"]["id"]),
        user: uuid(&v["me"]["user"]["id"]),
    };
    let [customer, supplier, product, variant] = std::array::from_fn(|_| Uuid::now_v7());
    let mut tx = Db::new(pool).tenant(app.org).await.unwrap();
    let warehouse = sqlx::query_scalar("SELECT id FROM warehouses").fetch_one(&mut *tx).await.unwrap();
    let sql = format!(
        "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, state_code) VALUES
           ('{customer}','{org}','customer','retailer','C','C','24'), ('{supplier}','{org}','supplier',NULL,'S','S','24');
         INSERT INTO products (id, organization_id, name, hsn_code, gst_rate) VALUES ('{product}','{org}','A','3004',18);
         INSERT INTO product_variants (id, organization_id, product_id, sku, sale_price, sale_price_includes_tax)
           VALUES ('{variant}','{org}','{product}','A',100,false);
         INSERT INTO stock_balances (id, organization_id, warehouse_id, variant_id, on_hand, avg_cost)
           VALUES ('{}','{org}','{warehouse}','{variant}',10,5);",
        Uuid::now_v7(),
        org = app.org
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    Old { app, warehouse, customer, supplier, variant }
}

impl Old {
    /// A pending order for one piece, priced as the server at 0006 did.
    async fn order(&self, no: &str, rate: Decimal) -> Uuid {
        let (id, half) = (Uuid::now_v7(), rate / dec!(2));
        let mut tx = Db::new(self.app.pool.clone()).tenant(self.app.org).await.unwrap();
        let sql = format!(
            "INSERT INTO sales_orders (id, organization_id, order_no, channel, customer_id, warehouse_id, status, place_of_supply,
               subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total, round_off, grand_total, created_by)
             VALUES ('{id}','{org}','{no}','wholesale','{c}','{w}','pending_approval','24',100,0,100,{half},{half},0,0,{total},'{user}');
             INSERT INTO sales_order_items (id, organization_id, order_id, line_no, variant_id, description, hsn_code, quantity,
               unit_price, price_includes_tax, discount_percent, gst_rate, discount, taxable, cgst, sgst, igst, line_total)
             VALUES ('{line}','{org}','{id}',1,'{v}','A','3004',1,100,false,0,{rate},0,100,{half},{half},0,{total});",
            org = self.app.org, c = self.customer, w = self.warehouse, user = self.app.user, v = self.variant,
            total = dec!(100) + rate, line = Uuid::now_v7(),
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }
    async fn receipt(&self, no: &str, supplier_no: &str, day: &str) {
        let mut tx = Db::new(self.app.pool.clone()).tenant(self.app.org).await.unwrap();
        let sql = format!(
            "INSERT INTO goods_receipts (id, organization_id, receipt_no, supplier_id, warehouse_id, supplier_invoice_no,
               supplier_invoice_date, taxable_total, cgst_total, sgst_total, igst_total, grand_total, created_by)
             VALUES ('{}','{}','{no}','{}','{}','{supplier_no}','{day}',10,0,0,0,10,'{}')",
            Uuid::now_v7(), self.app.org, self.supplier, self.warehouse, self.app.user,
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    async fn sell(&self, order: Uuid) -> (u16, Value) {
        let (status, v) =
            self.app.call("POST", &format!("/orders/{order}/approve"), None, Some(json!({}))).await;
        if !status.is_success() {
            return (status.as_u16(), v);
        }
        let (status, v) =
            self.app.call("POST", &format!("/orders/{order}/invoice"), None, Some(json!({}))).await;
        (status.as_u16(), v)
    }
}

/// The old rule let a supplier's INV-1 and inv-1 both be booked (that was QA-06). Receipts are append-only,
/// so whoever has such a pair cannot remove it before upgrading.
#[sqlx::test(migrations = false)]
async fn upgrade_with_invoice_numbers_that_differ_in_case(pool: PgPool) {
    let old = before_0007(pool, true).await;
    old.receipt("GRN/1", "INV-1", "2026-05-01").await;
    old.receipt("GRN/2", "INV-2", "2026-05-01").await;
    old.receipt("GRN/3", "inv-1", "2026-05-02").await;
    let result = migrate(&old.app.pool, 7..=8).await;
    assert!(result.is_ok(), "the server cannot be upgraded: {}", result.unwrap_err());
}

#[sqlx::test(migrations = false)]
async fn upgrade_of_a_registered_seller(pool: PgPool) {
    let old = before_0007(pool, true).await;
    old.receipt("GRN/1", "INV-1", "2026-03-31").await;
    let order = old.order("ORD/1", dec!(18)).await;
    migrate(&old.app.pool, 7..=8).await.unwrap();
    let (status, i) = old.sell(order).await;
    assert_eq!((status, &i["totals"]["cgst_total"]), (201, &json!("9.00")), "{i}");
}

/// Decision 14 was live before 0007, so an unregistered seller has open orders without GST.
#[sqlx::test(migrations = false)]
async fn upgrade_keeps_open_orders_of_an_unregistered_seller(pool: PgPool) {
    let old = before_0007(pool, false).await;
    let order = old.order("ORD/1", dec!(0)).await;
    migrate(&old.app.pool, 7..=8).await.unwrap();
    let (status, i) = old.sell(order).await;
    assert_eq!(status, 201, "an order without GST of a seller without GSTIN: {i}");
}

/// QA-10 again: priced without GST before the upgrade, registered since.
#[sqlx::test(migrations = false)]
async fn upgrade_does_not_invoice_untaxed_orders_under_a_gstin(pool: PgPool) {
    let old = before_0007(pool, false).await;
    let order = old.order("ORD/1", dec!(0)).await;
    migrate(&old.app.pool, 7..=8).await.unwrap();
    old.app.put("/organization", json!({"name": "Old", "state_code": "24", "gstin": gstin("24")})).await;
    let (status, i) = old.sell(order).await;
    assert_eq!(
        status, 409,
        "invoice with GSTIN {} and GST {} on goods taxed at 18 %",
        i["seller"]["gstin"], i["totals"]["cgst_total"]
    );
}
