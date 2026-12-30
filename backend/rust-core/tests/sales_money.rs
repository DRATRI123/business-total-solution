mod common;
mod sales_support;
use rust_decimal::{Decimal, dec};
use sales_support::{Shop, d, id, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn ret(items: &[(&Value, &str, bool)]) -> Value {
    let items: Vec<_> = items
        .iter()
        .map(|(i, q, restock)| json!({"invoice_item_id": i["id"], "quantity": q, "restock": restock}))
        .collect();
    json!({"reason": "damaged in transit", "items": items})
}
fn receipt(party: Uuid, amount: &str, allocations: Value) -> Value {
    json!({"direction": "in", "party_id": party, "method": "upi", "amount": amount, "allocations": allocations})
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn partial_then_completing_return_nets_to_zero(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "12", "33.33", false).await;
    let b = shop.product("Balm", "18", "99.99", true).await;
    shop.stock(a, Some(("S", "2090-01-01")), "2", "11.11").await;
    shop.stock(a, Some(("L", "2091-01-01")), "8", "12.34").await;
    shop.stock(b, None, "3", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let inv = shop.invoiced(c, vec![line(a, "7"), line(b, "3")]).await;
    let path = format!("/invoices/{}/returns", id(&inv["id"]));
    let total = d(&inv["totals"]["grand_total"]);
    // 233.31 + 14.00 + 14.00 (12%) and 299.97 inclusive: 561.28, rounded down
    assert_eq!((total, d(&inv["totals"]["round_off"])), (dec!(561), dec!(-0.28)));
    let items = inv["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);

    app.fails("POST", &path, Some(ret(&[(&items[1], "5.001", true)])), 422, "VALIDATION_FAILED").await;
    app.fails(
        "POST",
        &path,
        Some(ret(&[(&items[1], "3", true), (&items[1], "2.5", false)])),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.fails("POST", &path, Some(ret(&[(&items[1], "0", true)])), 422, "VALIDATION_FAILED").await;
    app.fails("POST", &path, Some(ret(&[(&items[1], "-1", true)])), 422, "VALIDATION_FAILED").await;
    app.fails("POST", &path, Some(ret(&[])), 422, "VALIDATION_FAILED").await;
    let ghost = json!({"id": Uuid::now_v7()});
    app.fails("POST", &path, Some(ret(&[(&ghost, "1", true)])), 422, "VALIDATION_FAILED").await;

    // One balm of three: a third of 254.21 + 22.88 + 22.88
    let (status, n1) =
        app.call("POST", &path, Some("return-key-1"), Some(ret(&[(&items[2], "1", true)]))).await;
    assert_eq!(status, 201, "{n1}");
    assert_eq!(
        (d(&n1["taxable_total"]), d(&n1["cgst_total"]), d(&n1["grand_total"])),
        (dec!(84.74), dec!(7.63), dec!(100))
    );
    let (_, again) =
        app.call("POST", &path, Some("return-key-1"), Some(ret(&[(&items[2], "1", true)]))).await;
    assert_eq!(n1["id"], again["id"]);
    // The same line twice, one part unsellable.
    let n2 = app.post(&path, ret(&[(&items[1], "1.5", true), (&items[1], "2", false)])).await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
    app.fails("POST", &path, Some(ret(&[(&items[1], "1.501", true)])), 422, "VALIDATION_FAILED").await;
    let n3 = app
        .post(&path, ret(&[(&items[2], "2", true), (&items[0], "2", true), (&items[1], "1.5", true)]))
        .await;
    let sum = |f: &str| [&n1, &n2, &n3].iter().map(|n| d(&n[f])).sum::<Decimal>();
    assert_eq!(sum("grand_total"), total);
    for f in ["taxable_total", "cgst_total", "sgst_total", "igst_total"] {
        assert_eq!(sum(f), d(&inv["totals"][f]), "{f}");
    }
    app.fails("POST", &path, Some(ret(&[(&items[0], "0.001", true)])), 422, "VALIDATION_FAILED").await;

    for account in ["1100", "2100", "2101", "4900"] {
        assert_eq!(shop.balance(account, None).await, dec!(0), "{account}");
    }
    assert_eq!(shop.balance("4000", None).await + shop.balance("4100", None).await, dec!(0));
    // Only the two unsellable units stay in cost of goods.
    assert_eq!(shop.balance("5000", None).await, dec!(24.68));
    assert_eq!((shop.on_hand(a).await.0, shop.on_hand(b).await.0), (dec!(8), dec!(3)));
    let after = app.get(&format!("/invoices/{}", id(&inv["id"]))).await;
    assert_eq!((after["payment_status"].as_str(), d(&after["amount_due"])), (Some("paid"), dec!(0)));
    assert_eq!(after["credit_notes"].as_array().unwrap().len(), 3);
    assert_eq!(d(&after["items"][1]["returned_qty"]), dec!(5));
    assert_eq!(app.get("/credit-notes?q=medico").await["total"], 3);
    let order = id(&inv["order_id"]);
    app.fails(
        "POST",
        &format!("/orders/{order}/dispatch"),
        Some(json!({"carrier": "x"})),
        409,
        "INVALID_STATE",
    )
    .await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_returns_cannot_exceed_the_sale(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "5", "100", false).await;
    shop.stock(a, None, "3", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let inv = shop.invoiced(c, vec![line(a, "3")]).await;
    let path = format!("/invoices/{}/returns", id(&inv["id"]));
    let body = ret(&[(&inv["items"][0], "2", true)]);
    let (x, y) = tokio::join!(
        app.call("POST", &path, None, Some(body.clone())),
        app.call("POST", &path, None, Some(body.clone())),
    );
    let mut codes = [x.0.as_u16(), y.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [201, 422]);
    assert_eq!(shop.on_hand(a).await.0, dec!(2));
    let mr = app.as_role("Medical Representative").await;
    mr.fails("POST", &path, Some(body), 403, "FORBIDDEN").await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn returning_paid_goods_leaves_an_advance(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "10", "50").await;
    let c = shop.customer("Medico", "24", Some("500"), 0).await;
    let inv = shop.invoiced(c, vec![line(a, "5")]).await;
    app.post("/payments", receipt(c, "300", Value::Null)).await;
    app.post(&format!("/invoices/{}/returns", id(&inv["id"])), ret(&[(&inv["items"][0], "4", true)])).await;
    let after = app.get(&format!("/invoices/{}", id(&inv["id"]))).await;
    assert_eq!((d(&after["amount_settled"]), d(&after["amount_due"])), (dec!(500), dec!(0)));
    assert_eq!(shop.balance("1100", Some(c)).await, dec!(-200));
    // The advance extends what can be bought on credit.
    shop.approved(c, vec![line(a, "7")]).await;
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn receipts_settle_oldest_first_or_as_told(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "100", "50").await;
    let c = shop.customer("Medico", "24", None, 30).await;
    let other = shop.customer("Other", "24", None, 0).await;
    let mut inv = vec![];
    for q in ["1", "2", "3"] {
        inv.push(id(&shop.invoiced(c, vec![line(a, q)]).await["id"]));
    }
    let foreign = id(&shop.invoiced(other, vec![line(a, "1")]).await["id"]);
    let due = async || {
        let mut out = vec![];
        for i in &inv {
            let v = app.get(&format!("/invoices/{i}")).await;
            out.push((d(&v["amount_due"]), v["payment_status"].as_str().unwrap().to_owned()));
        }
        out
    };
    let p = app.post("/payments", receipt(c, "250", Value::Null)).await;
    assert_eq!((d(&p["allocated"]), p["party_name"].as_str()), (dec!(250), Some("Medico")));
    assert!(p["payment_no"].as_str().unwrap().starts_with("RCT/"));
    assert_eq!(
        due().await,
        [(dec!(0), "paid".into()), (dec!(50), "partial".into()), (dec!(300), "unpaid".into())]
    );

    let bad = async |allocations: Value, amount: &str| {
        app.fails("POST", "/payments", Some(receipt(c, amount, allocations)), 422, "VALIDATION_FAILED").await;
    };
    bad(json!([{"invoice_id": inv[1], "amount": "50.01"}]), "100").await;
    bad(json!([{"invoice_id": inv[0], "amount": "1"}]), "100").await;
    bad(json!([{"invoice_id": foreign, "amount": "1"}]), "100").await;
    bad(json!([{"invoice_id": inv[2], "amount": "10"}, {"invoice_id": inv[2], "amount": "10"}]), "100").await;
    bad(json!([{"invoice_id": inv[2], "amount": "101"}]), "100").await;
    bad(json!([{"invoice_id": inv[2], "amount": "-1"}]), "100").await;
    bad(Value::Null, "0").await;
    bad(Value::Null, "1.005").await;
    bad(Value::Null, "99999999999999").await;

    app.post("/payments", receipt(c, "120", json!([{"invoice_id": inv[2], "amount": "100"}]))).await;
    let p = app.post("/payments", receipt(c, "10", json!([]))).await;
    assert_eq!(d(&p["allocated"]), dec!(0));
    assert_eq!(due().await.iter().map(|x| x.0).collect::<Vec<_>>(), [dec!(0), dec!(50), dec!(200)]);
    let p = app.post("/payments", receipt(c, "1000", Value::Null)).await;
    assert_eq!(d(&p["allocated"]), dec!(250));
    assert_eq!(shop.balance("1100", Some(c)).await, dec!(600) - dec!(1380));
    assert_eq!(shop.balance("1010", None).await, dec!(1380));
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_receipts_never_over_settle(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "100", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let inv = id(&shop.invoiced(c, vec![line(a, "1")]).await["id"]);
    let pay = |allocations: Value| app.call("POST", "/payments", None, Some(receipt(c, "80", allocations)));
    let (x, y, z) =
        tokio::join!(pay(Value::Null), pay(Value::Null), pay(json!([{"invoice_id": inv, "amount": "80"}])));
    assert_eq!((x.0.as_u16(), y.0.as_u16()), (201, 201));
    let explicit = if z.0 == 201 { dec!(80) } else { dec!(0) };
    let after = app.get(&format!("/invoices/{inv}")).await;
    assert_eq!(d(&after["amount_settled"]), dec!(100));
    assert_eq!(shop.balance("1100", Some(c)).await, dec!(100) - dec!(160) - explicit);
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn supplier_payments_and_permissions(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let c = shop.customer("Medico", "24", None, 0).await;
    let supplier = Uuid::now_v7();
    let mut tx = shop.tx().await;
    sqlx::query("INSERT INTO parties (id, organization_id, kind, code, name, state_code) VALUES ($1,$2,'supplier','S1','Maker','24')")
        .bind(supplier).bind(app.org).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let pid = Uuid::now_v7();
    let mut out =
        json!({"id": pid, "direction": "out", "party_id": supplier, "method": "cash", "amount": "75.50"});
    let accountant = app.as_role("Accountant").await;
    let mr = app.as_role("Medical Representative").await;
    let cashier = app.as_role("Cashier").await;
    mr.fails("POST", "/payments", Some(out.clone()), 403, "FORBIDDEN").await;
    let p = accountant.post("/payments", out.clone()).await;
    assert_eq!(id(&p["id"]), pid);
    assert_eq!(accountant.post("/payments", out.clone()).await, p);
    assert!(p["payment_no"].as_str().unwrap().starts_with("PAY/"));
    assert_eq!(
        (shop.balance("2000", Some(supplier)).await, shop.balance("1000", None).await),
        (dec!(75.50), dec!(-75.50))
    );
    out["id"] = json!(Uuid::now_v7());
    out["party_id"] = json!(Uuid::now_v7());
    app.fails("POST", "/payments", Some(out), 404, "NOT_FOUND").await;
    app.fails("POST", "/payments", Some(receipt(supplier, "1", Value::Null)), 404, "NOT_FOUND").await;
    mr.post("/payments", receipt(c, "10", Value::Null)).await;
    cashier.fails("POST", "/payments", Some(receipt(c, "10", Value::Null)), 403, "FORBIDDEN").await;
    mr.fails("GET", "/payments", None, 403, "FORBIDDEN").await;
    assert_eq!(app.get("/payments").await["total"], 2);
    assert_eq!(app.get("/payments?direction=out&method=cash&q=maker").await["total"], 1);
    assert_eq!(app.get(&format!("/payments?party_id={c}")).await["items"][0]["direction"], "in");
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
