//! Third review: cost of goods, returns, closed periods and the dashboard, one client at a time.
mod common;
mod recheck_support;
mod sales_support;

use businessos_server::kernel::ledger::{self, Account, Entry, credit, debit};
use chrono::{Duration, Utc};
use recheck_support::{Desk, Dice, batch_json, env};
use rust_decimal::{Decimal, dec};
use sales_support::{d, id};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// 5 sold early really cost 50. A later, dearer delivery has nothing to do with them.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_return_never_restores_more_than_the_goods_cost(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.shop.product("A", "0", "20", false).await;
    let i = k.sell(v, "5").await;
    k.receive(v, None, "5", "10").await;
    assert_eq!(k.books().await, (dec!(0), dec!(50)));
    k.receive(v, None, "10", "100").await;
    k.give_back(&i, 0, dec!(5)).await;
    k.app().assert_stock_value_booked().await;
    assert_eq!(k.books().await, (dec!(1050), dec!(0)), "15 pieces bought for 1050, none sold");
}

/// The goods were there, only reserved for an order. Their cost is known, yet it counts as a guess.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_return_of_goods_sold_from_under_an_order(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.shop.product("A", "0", "20", false).await;
    let c = k.shop.customer("C1", "24", None, 0).await;
    k.receive(v, None, "10", "10").await;
    k.shop.approved(c, vec![sales_support::line(v, "10")]).await;
    let i = k.sell(v, "5").await;
    assert_eq!(k.books().await, (dec!(50), dec!(50)));
    k.receive(v, None, "10", "100").await;
    k.give_back(&i, 0, dec!(5)).await;
    assert_eq!(k.books().await, (dec!(1100), dec!(0)), "20 pieces bought for 1100, none sold");
}

/// The same with batches: two early sales, covered at 10 and at 100. The first one comes back.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_return_restores_the_cost_of_its_own_sale(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.tracked("A", "0", "20", false).await;
    let first = k.sell(v, "5").await;
    k.receive(v, Some("B1"), "5", "10").await;
    k.sell(v, "5").await;
    k.receive(v, Some("B2"), "5", "100").await;
    assert_eq!(k.books().await, (dec!(0), dec!(550)));
    k.give_back(&first, 0, dec!(5)).await;
    k.app().assert_stock_value_booked().await;
    assert_eq!(k.books().await, (dec!(50), dec!(500)), "the goods sold first cost 50, those still sold 500");
}

/// The control: goods that were on the shelf when they were sold.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn ordinary_returns_restore_exactly_the_cost(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.shop.product("A", "0", "20", false).await;
    k.receive(v, None, "7", "1.4286").await;
    let i = k.sell(v, "3.333").await;
    k.receive(v, None, "10", "100").await;
    for q in [dec!(0.001), dec!(1.111), dec!(1.111), dec!(1.110)] {
        k.give_back(&i, 0, q).await;
        k.app().assert_stock_value_booked().await;
    }
    assert_eq!(k.books().await, (dec!(1010), dec!(0)));
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn returned_before_the_goods_arrive(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.tracked("A", "0", "20", false).await;
    let i = k.sell(v, "5").await;
    k.give_back(&i, 0, dec!(2)).await;
    k.receive(v, Some("B1"), "10", "12").await;
    assert_eq!(k.shop.on_hand(v).await.0, dec!(7));
    assert_eq!(k.books().await, (dec!(84), dec!(36)));
}

/// What comes back of an early sale has no batch, though the product is batch-tracked. It must be possible to
/// throw it away.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn returned_early_sales_can_be_written_off(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.tracked("A", "0", "20", false).await;
    let i = k.sell(v, "5").await;
    k.receive(v, Some("B1"), "10", "12").await;
    k.give_back(&i, 0, dec!(5)).await;
    let b = json!({"warehouse_id": k.shop.warehouse, "reason": "damaged", "opening": false,
        "lines": [{"variant_id": v, "quantity": "-5"}]});
    let (status, r) = k.app().call("POST", "/stock/adjustments", None, Some(b)).await;
    assert_eq!(status, 201, "5 pieces without a batch cannot be written off: {r}");
}

/// Three early sales, one returned while still owed; deliveries go to the oldest first, each at its own cost.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn deliveries_go_to_the_oldest_sale(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.tracked("A", "0", "20", false).await;
    let first = k.sell(v, "3").await;
    let second = k.sell(v, "3").await;
    let third = k.sell(v, "3").await;
    k.receive(v, Some("B1"), "4", "10").await; // 3 for the first, 1 for the second; 5 still owed at 10
    assert_eq!(k.books().await, (dec!(-50), dec!(90)));
    k.give_back(&second, 0, dec!(1)).await; // was still owed
    assert_eq!(k.books().await, (dec!(-40), dec!(80)));
    k.receive(v, Some("B2"), "10", "7").await; // 1 for the second, 3 for the third
    k.assert_early_sales_costed().await;
    assert_eq!(k.books().await, (dec!(42), dec!(68)));
    k.give_back(&second, 0, dec!(2)).await;
    assert_eq!(k.books().await, (dec!(59), dec!(51)));
    k.give_back(&third, 0, dec!(3)).await;
    k.give_back(&first, 0, dec!(3)).await;
    k.assert_early_sales_costed().await;
    k.app().assert_stock_value_booked().await;
    assert_eq!(k.books().await, (dec!(110), dec!(0)), "everything came back");
}

/// Nothing gets a date in a closed period, by any door, and closing waits for postings in progress.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn closed_means_closed(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.shop.product("A", "12", "20", false).await;
    let free = k.shop.product("Free", "0", "0", false).await;
    let c = k.shop.customer("C1", "24", None, 0).await;
    let (now, day) = (Utc::now(), Duration::days(1));
    let yesterday = k.local_date(now - day).await;

    // A posting for yesterday is under way when the books are closed.
    let mut tx = k.shop.tx().await;
    let entry = |n: &str| Entry {
        date: yesterday,
        ref_type: "test",
        ref_id: Uuid::now_v7(),
        narration: n.into(),
        lines: vec![debit(Account::Cash, dec!(1)), credit(Account::Bank, dec!(1))],
    };
    ledger::post(&mut tx, &k.shop.s, entry("in time")).await.unwrap();
    let app = k.app().clone();
    let close = tokio::spawn(async move {
        app.put("/accounting/closed-period", json!({"closed_until": yesterday})).await
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!close.is_finished(), "closed while a posting for that period was still open");
    tx.commit().await.unwrap();
    close.await.unwrap();
    let mut tx = k.shop.tx().await;
    assert!(ledger::post(&mut tx, &k.shop.s, entry("late")).await.is_err());
    drop(tx);

    let before = k.shop.count("SELECT count(*) FROM journal_entries").await;
    for item in [v, free] {
        let (status, r) =
            k.bill(k.shop.warehouse, vec![json!({"variant_id": item, "quantity": "1"})], 1).await;
        assert_eq!((status.as_u16(), &r["error"]["code"]), (409, &json!("PERIOD_CLOSED")), "{r}");
    }
    for allocations in [Value::Null, json!([])] {
        let mut p = json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "5", "paid_at": now - day});
        if allocations.is_array() {
            p["allocations"] = allocations;
        }
        k.app().fails("POST", "/payments", Some(p), 409, "PERIOD_CLOSED").await;
    }
    let p = json!({"id": Uuid::now_v7(), "direction": "out", "party_id": k.supplier, "method": "cash", "amount": "5", "paid_at": now - day});
    k.app().fails("POST", "/payments", Some(p), 409, "PERIOD_CLOSED").await;
    assert_eq!(k.shop.count("SELECT count(*) FROM journal_entries").await, before);
    assert_eq!(k.shop.count("SELECT count(*) FROM invoices").await, 0);
    assert_eq!(k.shop.count("SELECT count(*) FROM stock_movements").await, 0);
    // Goods received today for what was sold in the closed period are booked today.
    k.receive(v, None, "3", "10").await;
    k.app().put("/accounting/closed-period", json!({"closed_until": null})).await;
    let (status, r) = k.bill(k.shop.warehouse, vec![json!({"variant_id": v, "quantity": "1"})], 1).await;
    assert_eq!(status, 201, "{r}");
}

/// Costs of goods sold before they arrived belong to the day they arrive, in the ledger and on the dashboard.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn profit_per_period(pool: PgPool) {
    let k = Desk::new(pool).await;
    let v = k.tracked("A", "5", "20", false).await;
    let today = k.local_date(Utc::now()).await;
    let then = k.local_date(Utc::now() - Duration::days(9)).await;
    let (status, r) = k.bill(k.shop.warehouse, vec![json!({"variant_id": v, "quantity": "5"})], 9).await;
    assert_eq!(status, 201, "{r}");
    k.receive(v, Some("B"), "3", "11").await;
    for (from, to, profit) in [(then, then, dec!(100)), (today, today, dec!(-55)), (then, today, dec!(45))] {
        assert_eq!(k.profits(from, to).await, (profit, profit), "{from} to {to}");
    }
}

const GST_ADDS_UP: &str = "SELECT
   (SELECT count(*) FROM invoices i WHERE (taxable_total, cgst_total, sgst_total, igst_total) IS DISTINCT FROM
      (SELECT (sum(taxable), sum(cgst), sum(sgst), sum(igst)) FROM invoice_items t WHERE t.invoice_id = i.id))
 + (SELECT count(*) FROM invoice_items WHERE line_total <> taxable + cgst + sgst + igst OR cgst <> sgst)
 + (SELECT count(*) FROM credit_notes n WHERE (taxable_total, cgst_total, sgst_total, igst_total) IS DISTINCT FROM
      (SELECT (sum(taxable), sum(cgst), sum(sgst), sum(igst)) FROM credit_note_items t WHERE t.credit_note_id = n.id))
 + (SELECT count(*) FROM credit_note_items WHERE line_total <> taxable + cgst + sgst + igst)";

/// Lines from which more came back than was sold; the cost only of goods that were there when they were sold.
const OVER_RETURNED: &str = "SELECT count(*) FROM invoice_items t JOIN (SELECT invoice_item_id, sum(quantity) AS q, sum(cost) AS c,
     sum(taxable) AS x, sum(cgst + sgst + igst) AS g FROM credit_note_items GROUP BY 1) r ON r.invoice_item_id = t.id
   WHERE r.q > t.quantity OR r.x > t.taxable OR r.g > t.cgst + t.sgst + t.igst OR (NOT t.sold_short AND r.c > t.cost)
      OR (r.q = t.quantity AND (r.x <> t.taxable OR r.g <> t.cgst + t.sgst + t.igst))";

/// Every kind of stock document in random order, several lines each, bills up to 10 days old, shelves often below zero.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn random_documents(pool: PgPool) {
    let k = Desk::new(pool).await;
    let mut x = Dice(env("QA_SEED", 42) | 1);
    let goods = [
        (k.shop.product("A", "12", "20.55", false).await, false),
        (k.shop.product("B", "5", "3.33", true).await, false),
        (k.tracked("C", "18", "99.99", true).await, true),
        (k.tracked("D", "0", "7", false).await, true),
    ];
    let c = k.shop.customer("C1", "27", None, 0).await;
    let today = k.local_date(Utc::now()).await;
    let old = k.local_date(Utc::now() - Duration::days(10)).await;
    let mut invoices: Vec<Value> = vec![];
    let mut orders: Vec<Uuid> = vec![];
    let mut done = std::collections::BTreeMap::<String, u32>::new();
    for step in 0..env("QA_OPS", 220) {
        let w = x.of(&[k.shop.warehouse, k.other]);
        let to = if w == k.other { k.shop.warehouse } else { k.other };
        let kind = x.below(14);
        let mut lines = vec![];
        for _ in 0..1 + x.below(4) {
            let (v, tracked) = x.of(&goods);
            let qty = x.of(&["1", "0.001", "0.333", "2.125", "7", "33.333", "40"]);
            let batch = x.of(&["B1", "B2", "B3"]);
            let mut l = json!({"variant_id": v, "quantity": qty});
            match kind {
                0..=3 | 12 => l["discount_percent"] = json!(x.of(&["0", "0", "7.5", "33.333", "100"])),
                4..=6 | 10 => {
                    l["batch"] = if tracked { batch_json(batch) } else { Value::Null };
                    l["unit_cost"] = json!(x.of(&["0", "0.0049", "0.3349", "9.9999", "61.5"]));
                }
                11 => {
                    l["batch"] = if tracked && x.below(4) > 0 { batch_json(batch) } else { Value::Null };
                    l["quantity"] = json!(format!("-{qty}"));
                }
                _ => {}
            }
            lines.push(l);
        }
        let (name, (status, r)) = match kind {
            0..=3 => {
                let days = x.of(&[0, 0, 3, 10]);
                let r = k.bill(w, lines, days).await;
                assert_eq!(r.0, 201, "{}", r.1);
                invoices.push(r.1["invoice"].clone());
                ("bill", r)
            }
            4..=6 => {
                let b = k.receipt(w, lines, today);
                ("receipt", k.app().call("POST", "/goods-receipts", None, Some(b)).await)
            }
            7 | 8 if !invoices.is_empty() => {
                let i = &invoices[x.below(invoices.len())];
                let mut items = vec![];
                for l in i["items"].as_array().unwrap() {
                    let q = d(&l["quantity"]);
                    let q = [q, (q / dec!(3)).round_dp(3), (q / dec!(2)).round_dp(3)][x.below(3)];
                    if q > Decimal::ZERO && x.below(3) > 0 {
                        items.push(
                            json!({"invoice_item_id": l["id"], "quantity": q, "restock": x.below(4) > 0}),
                        );
                    }
                }
                if items.is_empty() {
                    continue;
                }
                let path = format!("/invoices/{}/returns", i["id"].as_str().unwrap());
                let b = json!({"reason": "x", "items": items});
                ("return", k.app().call("POST", &path, None, Some(b)).await)
            }
            9 => {
                // Whatever is there, batches included.
                let rows: Vec<(Uuid, Option<Uuid>, Decimal)> = sqlx::query_as(
                    "SELECT variant_id, batch_id, on_hand - reserved FROM stock_balances
                     WHERE warehouse_id = $1 AND on_hand - reserved > 0 ORDER BY id",
                )
                .bind(w)
                .fetch_all(&mut *k.shop.tx().await)
                .await
                .unwrap();
                if rows.is_empty() {
                    continue;
                }
                let (v, b, q) = rows[x.below(rows.len())];
                let q = [q, (q / dec!(3)).round_dp(3).max(dec!(0.001))][x.below(2)];
                let b = json!({"from_warehouse_id": w, "to_warehouse_id": to, "lines": [{"variant_id": v, "batch_id": b, "quantity": q}]});
                ("transfer", k.app().call("POST", "/stock/transfers", None, Some(b)).await)
            }
            10 | 11 => {
                let b = json!({"warehouse_id": w, "reason": "x", "opening": kind == 10 && x.below(3) == 0, "lines": lines});
                ("adjust", k.app().call("POST", "/stock/adjustments", None, Some(b)).await)
            }
            12 => {
                let mut b = sales_support::order(c, lines);
                b["warehouse_id"] = json!(w);
                let o = id(&k.app().post("/orders", b).await["id"]);
                let r = k.app().call("POST", &format!("/orders/{o}/approve"), None, Some(json!({}))).await;
                if r.0.is_success() {
                    orders.push(o);
                }
                ("approve", r)
            }
            _ if !orders.is_empty() => {
                let o = orders.swap_remove(x.below(orders.len()));
                let r = k.app().call("POST", &format!("/orders/{o}/invoice"), None, Some(json!({}))).await;
                if r.0.is_success() {
                    invoices.push(r.1.clone());
                }
                ("invoice", r)
            }
            _ => continue,
        };
        assert!(!status.is_server_error(), "step {step} {name}: {r}");
        *done
            .entry(format!("{name} {} {}", status.as_u16(), r["error"]["code"].as_str().unwrap_or("")))
            .or_default() += 1;
        k.app().assert_stock_value_booked().await;
        k.assert_early_sales_costed().await;
        if step % 10 == 9 {
            for (from, to) in [(today, today), (old, old), (old, today)] {
                let (ledger, shown) = k.profits(from, to).await;
                assert_eq!(shown, ledger, "step {step} {name}: dashboard and ledger, {from} to {to}");
            }
        }
    }
    println!("{done:#?}");
    k.app().assert_books_consistent().await;
    assert_eq!(k.shop.count(GST_ADDS_UP).await, 0, "GST of the lines");
    assert_eq!(k.shop.count(OVER_RETURNED).await, 0, "more came back than was sold");
}
