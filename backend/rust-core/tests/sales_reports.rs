//! The reports are written by another module; this checks them against documents made through the sales routes.
mod common;
mod sales_support;
use rust_decimal::dec;
use sales_support::{Shop, d, id, line};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn reports_agree_with_sales_documents(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "12", "100", false).await;
    let opening = json!({"warehouse_id": shop.warehouse, "opening": true, "reason": "opening",
        "lines": [{"variant_id": a, "quantity": "20", "unit_cost": "40"}]});
    app.post("/stock/adjustments", opening).await;
    let near = shop.customer("Near", "24", None, 0).await;
    let far = shop.customer("Far", "27", None, 0).await;
    // 1000 + 60 + 60, then 4 of 10 back (2 of them unsellable), then 300 paid
    let inv = shop.invoiced(near, vec![line(a, "10")]).await;
    shop.invoiced(far, vec![line(a, "5")]).await;
    let item = &inv["items"][0]["id"];
    let back = json!({"reason": "short expiry", "items": [
        {"invoice_item_id": item, "quantity": "2", "restock": true}, {"invoice_item_id": item, "quantity": "2", "restock": false}]});
    let note = app.post(&format!("/invoices/{}/returns", id(&inv["id"])), back).await;
    assert_eq!(d(&note["grand_total"]), dec!(448));
    app.post("/payments", json!({"direction": "in", "party_id": near, "method": "upi", "amount": "300"}))
        .await;
    shop.order(near, vec![line(a, "1")]).await;

    let r = app.get("/reports/dashboard").await;
    let money = |v: &Value, f: &str| d(&v[f]);
    assert_eq!((money(&r, "net_sales"), r["invoice_count"].as_i64()), (dec!(1100), Some(2)));
    assert_eq!((money(&r, "receivables"), money(&r, "collections")), (dec!(932), dec!(300)));
    assert_eq!((money(&r, "overdue_receivables"), r["orders_pending_approval"].as_i64()), (dec!(0), Some(1)));
    assert_eq!(
        (r["sales_by_channel"][0]["channel"].as_str(), money(&r["sales_by_channel"][0], "net_sales")),
        (Some("wholesale"), dec!(1100))
    );
    let top = &r["top_products"][0];
    assert_eq!(
        (money(top, "quantity"), money(top, "net_sales"), money(top, "gross_profit")),
        (dec!(11), dec!(1100), dec!(580))
    );

    let g = app.get("/reports/gst-summary").await;
    let row = &g["outward"][0];
    assert_eq!(g["outward"].as_array().unwrap().len(), 1);
    assert_eq!(
        (row["hsn_code"].as_str(), money(row, "gst_rate"), money(row, "quantity"), money(row, "taxable")),
        (Some("3004"), dec!(12), dec!(11), dec!(1100))
    );
    assert_eq!((money(row, "cgst"), money(row, "sgst"), money(row, "igst")), (dec!(36), dec!(36), dec!(60)));
    assert_eq!(money(&g, "output_tax"), dec!(132));

    let aging = app.get("/reports/receivables-aging").await;
    let rows: Vec<_> = aging
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["customer_name"].as_str().unwrap(), money(x, "current"), money(x, "total")))
        .collect();
    assert_eq!(rows, [("Far", dec!(560), dec!(560)), ("Near", dec!(372), dec!(372))]);

    let t = app.get("/accounting/trial-balance").await;
    assert_eq!((money(&t, "total_debit"), money(&t, "total_credit")), (dec!(2432), dec!(2432)));
    for (code, want) in [
        ("1010", dec!(300)),
        ("1100", dec!(932)),
        ("1200", dec!(280)),
        ("2100", dec!(-36)),
        ("2101", dec!(-36)),
        ("2102", dec!(-60)),
        ("3000", dec!(-800)),
        ("4000", dec!(-1500)),
        ("4100", dec!(400)),
        ("5000", dec!(520)),
    ] {
        let row = t["rows"].as_array().unwrap().iter().find(|x| x["code"] == code).unwrap();
        assert_eq!(money(row, "debit") - money(row, "credit"), want, "{code}");
    }
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
