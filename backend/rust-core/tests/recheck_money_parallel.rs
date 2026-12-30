//! Third review: stock below zero with several clients at once.
mod common;
mod recheck_support;
mod sales_support;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use recheck_support::{Desk, Dice, batch_json, env};
use rust_decimal::{Decimal, dec};
use sales_support::d;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// The first delivery of a product is being saved while a till sends a bill for it.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_bill_during_the_first_delivery(pool: PgPool) {
    let k = Arc::new(Desk::new(pool).await);
    let other = k.shop.product("Other", "0", "20", false).await;
    let v = k.tracked("A", "0", "20", false).await;
    k.receive(other, None, "1", "1").await;
    // Holds the delivery between moving the stock and saving the document.
    let mut hold = k.shop.tx().await;
    sqlx::query("SELECT 1 FROM document_sequences WHERE series = 'GRN' FOR UPDATE")
        .execute(&mut *hold)
        .await
        .unwrap();
    let delivery = tokio::spawn({
        let k = k.clone();
        async move { k.receive(v, Some("B1"), "10", "12").await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let sale = tokio::spawn({
        let k = k.clone();
        async move { k.sell(v, "5").await }
    });
    tokio::time::sleep(Duration::from_millis(700)).await;
    hold.commit().await.unwrap();
    delivery.await.unwrap();
    sale.await.unwrap();
    k.app().assert_stock_value_booked().await;
    let rows: Vec<Decimal> = sqlx::query_scalar(
        "SELECT on_hand FROM stock_balances WHERE variant_id = $1 AND on_hand <> 0 ORDER BY 1",
    )
    .bind(v)
    .fetch_all(&mut *k.shop.tx().await)
    .await
    .unwrap();
    assert_eq!(rows, [dec!(5)], "10 came, 5 went; the shelf must not show 10 and a debt of 5");
    assert_eq!(k.books().await, (dec!(61), dec!(60)));
}

/// A return into a batch and a bill for the same goods, while some are still owed. Both wait for the balance without a
/// batch, the bill first; the return already holds the batch, which the bill needs next.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_return_and_a_bill_do_not_deadlock(pool: PgPool) {
    let k = Arc::new(Desk::new(pool).await);
    let v = k.tracked("A", "0", "20", false).await;
    k.sell(v, "1").await; // the balance without a batch is the older row
    k.receive(v, Some("B1"), "11", "12").await;
    let i = k.sell(v, "10").await;
    k.sell(v, "5").await;
    let mut hold = k.shop.tx().await;
    sqlx::query("SELECT 1 FROM stock_balances WHERE variant_id = $1 AND batch_id IS NULL FOR UPDATE")
        .bind(v)
        .execute(&mut *hold)
        .await
        .unwrap();
    let wait = || tokio::time::sleep(Duration::from_millis(500));
    let bill = tokio::spawn({
        let k = k.clone();
        async move { k.bill(k.shop.warehouse, vec![json!({"variant_id": v, "quantity": "1"})], 0).await }
    });
    wait().await;
    let returned = tokio::spawn({
        let (k, i) = (k.clone(), i.clone());
        async move {
            let path = format!("/invoices/{}/returns", i["id"].as_str().unwrap());
            let items = json!([{"invoice_item_id": i["items"][0]["id"], "quantity": "1", "restock": true}]);
            k.app().call("POST", &path, None, Some(json!({"reason": "x", "items": items}))).await
        }
    });
    wait().await;
    hold.commit().await.unwrap();
    let (bill, returned) = (bill.await.unwrap(), returned.await.unwrap());
    k.app().assert_stock_value_booked().await;
    assert_eq!(
        (bill.0.as_u16(), returned.0.as_u16()),
        (201, 201),
        "{} {}",
        bill.1["error"],
        returned.1["error"]
    );
}

/// More of a batch arrives while it is being sold. Nothing is below zero. The bill waits for the balance first; the
/// delivery already holds the batch, which the bill refers to.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_delivery_and_a_bill_do_not_deadlock(pool: PgPool) {
    let k = Arc::new(Desk::new(pool).await);
    let v = k.tracked("A", "0", "20", false).await;
    k.receive(v, Some("B1"), "10", "12").await;
    let mut hold = k.shop.tx().await;
    sqlx::query("SELECT 1 FROM stock_balances WHERE variant_id = $1 FOR UPDATE")
        .bind(v)
        .execute(&mut *hold)
        .await
        .unwrap();
    let wait = || tokio::time::sleep(Duration::from_millis(500));
    let bill = tokio::spawn({
        let k = k.clone();
        async move {
            let b = json!({"id": Uuid::now_v7(), "items": [{"variant_id": v, "quantity": "1"}],
                "tenders": [{"method": "cash", "amount": "20"}]});
            k.app().call("POST", "/pos/sales", None, Some(b)).await
        }
    });
    wait().await;
    let delivery = tokio::spawn({
        let k = k.clone();
        async move {
            let day = k.local_date(Utc::now()).await;
            let item =
                json!({"variant_id": v, "batch": batch_json("B1"), "quantity": "5", "unit_cost": "12"});
            let b = k.receipt(k.shop.warehouse, vec![item], day);
            k.app().call("POST", "/goods-receipts", None, Some(b)).await
        }
    });
    wait().await;
    hold.commit().await.unwrap();
    let (bill, delivery) = (bill.await.unwrap(), delivery.await.unwrap());
    assert_eq!(
        (bill.0.as_u16(), delivery.0.as_u16()),
        (201, 201),
        "{} {}",
        bill.1["error"],
        delivery.1["error"]
    );
}

async fn client(k: Arc<Desk>, goods: Vec<(Uuid, bool)>, shared: Arc<Mutex<Shared>>, seed: u64) {
    let mut x = Dice(seed | 1);
    let today = k.local_date(Utc::now()).await;
    for _ in 0..env("QA_OPS", 40) {
        let w = x.of(&[k.shop.warehouse, k.other]);
        let to = if w == k.other { k.shop.warehouse } else { k.other };
        let kind = x.below(10);
        let mut lines = vec![];
        for _ in 0..1 + x.below(3) {
            let (v, tracked) = x.of(&goods);
            let mut l = json!({"variant_id": v, "quantity": x.of(&["1", "0.333", "7", "12.125", "20"])});
            if kind > 3 {
                l["batch"] = if tracked { batch_json(x.of(&["B1", "B2"])) } else { Value::Null };
                l["unit_cost"] = json!(x.of(&["0.3349", "9.9999", "61.5"]));
            }
            lines.push(l);
        }
        let picked = {
            let s = shared.lock().unwrap();
            (!s.invoices.is_empty()).then(|| s.invoices[x.below(s.invoices.len())].clone())
        };
        let (name, (status, r)) = match kind {
            0..=3 => ("bill", k.bill(w, lines, 0).await),
            4 | 5 => {
                let b = k.receipt(w, lines, today);
                ("receipt", k.app().call("POST", "/goods-receipts", None, Some(b)).await)
            }
            6 | 7 => {
                let Some(i) = picked else { continue };
                let mut items = vec![];
                for l in i["items"].as_array().unwrap() {
                    let q = (d(&l["quantity"]) / dec!(2)).round_dp(3);
                    items.push(json!({"invoice_item_id": l["id"], "quantity": q, "restock": true}));
                }
                let path = format!("/invoices/{}/returns", i["id"].as_str().unwrap());
                let b = json!({"reason": "x", "items": items});
                ("return", k.app().call("POST", &path, None, Some(b)).await)
            }
            8 => {
                let v = goods[0].0;
                let b = json!({"from_warehouse_id": w, "to_warehouse_id": to, "lines": [{"variant_id": v, "quantity": "1.5"}]});
                ("transfer", k.app().call("POST", "/stock/transfers", None, Some(b)).await)
            }
            _ => {
                let b = json!({"warehouse_id": w, "reason": "x", "opening": false, "lines": lines});
                ("adjust", k.app().call("POST", "/stock/adjustments", None, Some(b)).await)
            }
        };
        let mut s = shared.lock().unwrap();
        *s.outcomes
            .entry(format!("{name} {} {}", status.as_u16(), r["error"]["code"].as_str().unwrap_or("")))
            .or_default() += 1;
        if status.is_server_error() {
            s.broken.push(format!("{name}: {r}"));
        }
        if name == "bill" && status.is_success() {
            s.invoices.push(r["invoice"].clone());
        }
    }
}

#[derive(Default)]
struct Shared {
    invoices: Vec<Value>,
    outcomes: BTreeMap<String, u32>,
    broken: Vec<String>,
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn random_clients_below_zero(pool: PgPool) {
    let k = Arc::new(Desk::new(pool).await);
    let goods = vec![
        (k.shop.product("A", "12", "20.55", false).await, false),
        (k.tracked("B", "18", "99.99", true).await, true),
        (k.tracked("C", "5", "7", false).await, true),
    ];
    let shared = Arc::new(Mutex::new(Shared::default()));
    let seed = env("QA_SEED", 42);
    let all: Vec<_> = (0..env("QA_CLIENTS", 6))
        .map(|n| {
            tokio::spawn(client(
                k.clone(),
                goods.clone(),
                shared.clone(),
                seed.wrapping_mul(2654435761 + n * 97),
            ))
        })
        .collect();
    for c in all {
        c.await.unwrap();
    }
    let s = std::mem::take(&mut *shared.lock().unwrap());
    println!("{:#?}", s.outcomes);
    assert!(s.broken.is_empty(), "{:#?}", s.broken);
    k.app().assert_books_consistent().await;
    k.app().assert_stock_value_booked().await;
    k.assert_early_sales_costed().await;
    assert!(!s.outcomes.keys().any(|o| o.contains("RETRY")), "deadlocks");
    let over = k
        .shop
        .count(
            "SELECT count(*) FROM invoice_items t WHERE t.quantity < (SELECT coalesce(sum(quantity), 0) FROM credit_note_items r
             WHERE r.invoice_item_id = t.id)",
        )
        .await;
    assert_eq!(over, 0, "more came back than was sold");
    let today = k.local_date(Utc::now()).await;
    let (ledger, shown) = k.profits(today, today).await;
    assert_eq!(shown, ledger, "dashboard and ledger");
}
