mod common;
mod sales_support;
use businessos_domain::numbering::document_no;
use rust_decimal::dec;
use sales_support::{Shop, d, id, line, order};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn far(gstin: Option<String>) -> Value {
    json!({"code": "MUM", "name": "Mumbai", "state_code": "27", "gstin": gstin, "address": "Dock 4, Mumbai",
        "is_default": false, "is_active": true})
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn the_warehouse_decides_the_registration(pool: PgPool) {
    let mut shop = Shop::new(pool).await;
    let a = shop.product("Tonic", "12", "100", false).await;
    let home = shop.warehouse;
    shop.sql("UPDATE organizations SET address = 'Head office' WHERE id = $1", shop.app.org).await;
    shop.stock(a, None, "10", "50").await;
    let mumbai = id(&shop.app.post("/warehouses", far(None)).await["id"]);
    shop.warehouse = mumbai;
    shop.stock(a, None, "10", "50").await;
    let app = &shop.app;
    let c = shop.customer("Medico", "27", None, 0).await;

    let mut o = order(c, vec![line(a, "1")]);
    o["warehouse_id"] = json!(mumbai);
    app.fails("POST", "/orders/quote", Some(o.clone()), 409, "INVALID_STATE").await;
    app.fails("POST", "/orders", Some(o.clone()), 409, "INVALID_STATE").await;
    let sale = |w: Uuid| {
        json!({"id": Uuid::now_v7(), "warehouse_id": w, "items": [line(a, "1")],
            "tenders": [{"method": "cash", "amount": "112"}]})
    };
    app.fails("POST", "/pos/sales", Some(sale(mumbai)), 409, "INVALID_STATE").await;

    let path = format!("/warehouses/{mumbai}");
    app.put(&path, far(Some(common::gstin("27")))).await;
    let approved = id(&app.post("/orders", o.clone()).await["id"]);
    let pending = id(&app.post("/orders", o.clone()).await["id"]);
    app.post(&format!("/orders/{approved}/approve"), json!({})).await;
    // The registration can be withdrawn at any point before the invoice.
    app.put(&path, far(None)).await;
    app.fails("POST", &format!("/orders/{pending}/approve"), Some(json!({})), 409, "INVALID_STATE").await;
    app.fails("POST", &format!("/orders/{approved}/invoice"), None, 409, "INVALID_STATE").await;
    app.put(&path, far(Some(common::gstin("27")))).await;

    let inv = app.post(&format!("/orders/{approved}/invoice"), json!({})).await;
    let seller = &inv["seller"];
    assert_eq!(
        (&seller["gstin"], &seller["state_code"], &seller["address"]),
        (&json!(common::gstin("27")), &json!("27"), &json!("Dock 4, Mumbai"))
    );
    assert_eq!((d(&inv["totals"]["cgst_total"]), d(&inv["totals"]["igst_total"])), (dec!(6), dec!(0)));

    let own = app.get("/organization").await;
    let inv = app.post("/pos/sales", sale(home)).await["invoice"].clone();
    let seller = &inv["seller"];
    assert_eq!(
        (&seller["gstin"], &seller["state_code"], &seller["address"]),
        (&own["gstin"], &json!("24"), &json!("Head office"))
    );
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_printed_bill_of_an_unregistered_warehouse_is_booked(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Balm", "18", "118", true).await;
    let mumbai = app.post("/warehouses", far(None)).await["id"].clone();
    let till = app.post("/sync/devices", json!({"name": "Till", "warehouse_id": mumbai})).await;
    let bill = json!({"id": Uuid::now_v7(), "tenders": [{"method": "cash", "amount": "118"}],
        "items": [{"variant_id": a, "quantity": "1", "unit_price": "118", "price_includes_tax": true, "gst_rate": "18"}],
        "offline": {"device_id": till["id"], "billed_at": "2026-06-01T06:30:00Z", "grand_total": "118",
            "invoice_no": document_no("P01", "2026-06-01".parse().unwrap(), 1)}});
    let r = app.post("/pos/sales", bill).await;
    assert!(r["warnings"].to_string().contains("has no GSTIN"), "{r}");
    let seller = &r["invoice"]["seller"];
    assert_eq!((&seller["gstin"], &seller["state_code"]), (&Value::Null, &json!("27")));
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn an_unregistered_seller_charges_no_gst(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let plus_tax = shop.product("Tonic", "12", "100", false).await;
    let incl_tax = shop.product("Balm", "18", "118", true).await;
    shop.stock(plus_tax, None, "10", "50").await;
    shop.stock(incl_tax, None, "10", "50").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let body = |gstin: Option<String>| {
        json!({"name": "Shop", "legal_name": null, "gstin": gstin, "state_code": "24", "address": null,
            "phone": null, "email": null})
    };
    let items = || vec![line(plus_tax, "1"), line(incl_tax, "1")];

    app.put("/organization", body(None)).await;
    let inv = shop.invoiced(c, items()).await;
    let t = &inv["totals"];
    assert_eq!(
        (d(&t["taxable_total"]), d(&t["cgst_total"]), d(&t["grand_total"])),
        (dec!(218), dec!(0), dec!(218))
    );
    assert_eq!(inv["seller"]["gstin"], Value::Null);

    app.put("/organization", body(Some(common::gstin("24")))).await;
    let t = shop.invoiced(c, items()).await["totals"].clone();
    assert_eq!(
        (d(&t["taxable_total"]), d(&t["cgst_total"]), d(&t["grand_total"])),
        (dec!(200), dec!(15), dec!(230))
    );
    app.assert_books_consistent().await;
    app.assert_stock_value_booked().await;
}
