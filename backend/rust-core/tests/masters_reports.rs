mod common;
use businessos_server::db::{Db, Tx};
use chrono::{Duration, NaiveDate};
use common::TestApp;
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("not a decimal string: {v}")).parse().unwrap()
}

struct Sale<'a> {
    customer: Uuid,
    channel: &'a str,
    date: NaiveDate,
    due: NaiveDate,
    qty: Decimal,
    taxable: Decimal,
    settled: Decimal,
}

/// Invoice with one line at 12 % (CGST + SGST), cost 40 per unit. Returns (invoice, line).
async fn invoice(tx: &mut Tx, app: &TestApp, variant: Uuid, s: Sale<'_>) -> (Uuid, Uuid) {
    let (order, inv, item) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let half = s.taxable * dec!(0.06);
    let total = s.taxable + half + half;
    sqlx::query(
        "INSERT INTO sales_orders (id, organization_id, order_no, channel, customer_id, warehouse_id, status, place_of_supply,
           subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total, round_off, grand_total, created_by, seller_registered)
         SELECT $1, $2, $1::text, $3, $4, id, 'invoiced', '24', $5, 0, $5, $6, $6, 0, 0, $7, $8, true FROM warehouses",
    )
    .bind(order).bind(app.org).bind(s.channel).bind(s.customer).bind(s.taxable).bind(half).bind(total).bind(app.user)
    .execute(&mut **tx).await.unwrap();
    sqlx::query(
        "INSERT INTO invoices (id, organization_id, invoice_no, order_id, customer_id, warehouse_id, invoice_date, due_date,
           place_of_supply, seller, buyer, subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total,
           round_off, grand_total, amount_settled, created_by)
         SELECT $1, $2, right($1::text, 12), $3, $4, id, $5, $6, '24', '{}', '{}', $7, 0, $7, $8, $8, 0, 0, $9, $10, $11 FROM warehouses",
    )
    .bind(inv).bind(app.org).bind(order).bind(s.customer).bind(s.date).bind(s.due).bind(s.taxable).bind(half).bind(total)
    .bind(s.settled).bind(app.user)
    .execute(&mut **tx).await.unwrap();
    sqlx::query(
        "INSERT INTO invoice_items (id, organization_id, invoice_id, line_no, variant_id, description, hsn_code, quantity, unit_price,
           price_includes_tax, discount_percent, gst_rate, discount, taxable, cgst, sgst, igst, line_total, unit_cost, cost, sold_short)
         VALUES ($1,$2,$3,1,$4,'x','3004',$5,100,false,0,12,0,$6,$7,$7,0,$8,40,$5*40,false)",
    )
    .bind(item).bind(app.org).bind(inv).bind(variant).bind(s.qty).bind(s.taxable).bind(half).bind(total)
    .execute(&mut **tx).await.unwrap();
    (inv, item)
}

/// `at` is UTC.
async fn credit_note(
    tx: &mut Tx,
    app: &TestApp,
    (inv, item): (Uuid, Uuid),
    qty: Decimal,
    taxable: Decimal,
    restock: bool,
    at: &str,
) {
    let id = Uuid::now_v7();
    let half = taxable * dec!(0.06);
    sqlx::query(
        "INSERT INTO credit_notes (id, organization_id, credit_note_no, invoice_id, customer_id, reason, taxable_total, cgst_total,
           sgst_total, igst_total, round_off, grand_total, settled_on_invoice, created_by, created_at)
         SELECT $1, $2, right($1::text, 12), id, customer_id, 'r', $4, $5, $5, 0, 0, $4+$5+$5, 0, $6, $7::timestamptz FROM invoices WHERE id = $3",
    )
    .bind(id).bind(app.org).bind(inv).bind(taxable).bind(half).bind(app.user).bind(at)
    .execute(&mut **tx).await.unwrap();
    sqlx::query(
        "INSERT INTO credit_note_items (id, organization_id, credit_note_id, invoice_item_id, quantity, restock, taxable, cgst, sgst, igst, line_total, cost)
         VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6,$7,$7,0,$6+$7+$7, CASE WHEN $5 THEN $4 * 40 ELSE 0 END)",
    )
    .bind(app.org).bind(id).bind(item).bind(qty).bind(restock).bind(taxable).bind(half)
    .execute(&mut **tx).await.unwrap();
}

async fn setup(pool: &PgPool) -> (TestApp, Uuid, Uuid) {
    let app = TestApp::new(pool.clone()).await;
    let p = app.post("/products", json!({"category_id": null, "name": "Arjuna", "brand": null, "description": null, "hsn_code": "3004",
        "gst_rate": "12", "unit": "pcs", "track_batches": false, "is_active": true, "version": null, "variants": [
          {"id": null, "sku": "ARJ", "barcode": null, "name": "", "mrp": null, "sale_price": "100", "sale_price_includes_tax": false,
           "purchase_price": "40", "reorder_level": "0", "is_active": true}]})).await;
    let c = app.get("/customers").await["items"][0]["id"].as_str().unwrap().parse().unwrap();
    (app, p["variants"][0]["id"].as_str().unwrap().parse().unwrap(), c)
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn dashboard_and_gst_summary(pool: PgPool) {
    let (app, variant, customer) = setup(&pool).await;
    let day = |s: &str| s.parse::<NaiveDate>().unwrap();
    let sale = |channel, date, qty: Decimal| Sale {
        customer,
        channel,
        date: day(date),
        due: day(date),
        qty,
        taxable: qty * dec!(100),
        settled: dec!(0),
    };
    let mut tx = Db::new(pool.clone()).tenant(app.org).await.unwrap();
    let a = invoice(&mut tx, &app, variant, sale("retail", "2026-05-01", dec!(10))).await;
    invoice(&mut tx, &app, variant, sale("pos", "2026-05-31", dec!(2))).await;
    invoice(&mut tx, &app, variant, sale("pos", "2026-04-02", dec!(3))).await;
    invoice(&mut tx, &app, variant, sale("pos", "2026-03-30", dec!(5))).await;
    // 31 May 20:00 UTC is already 1 June in India; 30 April 20:00 UTC is 1 May.
    credit_note(&mut tx, &app, a, dec!(1), dec!(100), true, "2026-05-31T20:00:00Z").await;
    credit_note(&mut tx, &app, a, dec!(2), dec!(200), false, "2026-04-30T20:00:00Z").await;
    for (at, amount) in [
        ("2026-04-30T18:29:59Z", 1),
        ("2026-04-30T18:30:00Z", 20),
        ("2026-05-31T18:29:59Z", 300),
        ("2026-05-31T18:30:00Z", 4000),
    ] {
        sqlx::query("INSERT INTO payments (id, organization_id, payment_no, direction, party_id, method, amount, paid_at, created_by) VALUES ($1,$2,$1::text,'in',$3,'cash',$4,$5::timestamptz,$6)")
            .bind(Uuid::now_v7()).bind(app.org).bind(customer).bind(Decimal::from(amount)).bind(at).bind(app.user).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    let v = app.get("/reports/dashboard?from=2026-05-01&to=2026-05-31").await;
    assert_eq!((d(&v["net_sales"]), v["invoice_count"].as_i64()), (dec!(1000), Some(2)));
    // The 31 days before: 31 March to 30 April.
    assert_eq!(d(&v["previous_net_sales"]), dec!(300));
    assert_eq!(d(&v["collections"]), dec!(320));
    let days = v["sales_by_day"].as_array().unwrap();
    assert_eq!(
        (days.len(), d(&days[0]["net_sales"]), d(&days[1]["net_sales"]), d(&days[30]["net_sales"])),
        (31, dec!(800), dec!(0), dec!(200))
    );
    assert_eq!(
        (
            &v["sales_by_channel"][0]["channel"],
            d(&v["sales_by_channel"][0]["net_sales"]),
            &v["sales_by_channel"][1]["channel"]
        ),
        (&json!("retail"), dec!(800), &json!("pos"))
    );
    let top = &v["top_products"][0];
    // 12 sold and 2 returned unsellable: 1000 of sales against 12 x 40 of cost.
    assert_eq!(
        (d(&top["quantity"]), d(&top["net_sales"]), d(&top["gross_profit"])),
        (dec!(10), dec!(1000), dec!(520))
    );
    let june = app.get("/reports/dashboard?from=2026-06-01&to=2026-06-01").await;
    assert_eq!((d(&june["net_sales"]), d(&june["top_products"][0]["gross_profit"])), (dec!(-100), dec!(-60)));
    let sm = app.as_role("Sales Manager").await;
    assert_eq!(
        d(
            &sm.get("/reports/dashboard?from=2026-05-01&to=2026-05-31").await["top_products"][0]["gross_profit"]
        ),
        dec!(0)
    );

    let g = app.get("/reports/gst-summary?from=2026-05-01&to=2026-05-31").await;
    assert_eq!(g["outward"].as_array().unwrap().len(), 1);
    let row = &g["outward"][0];
    assert_eq!(
        (&row["hsn_code"], d(&row["quantity"]), d(&row["taxable"]), d(&row["cgst"])),
        (&json!("3004"), dec!(10), dec!(1000), dec!(60))
    );
    assert_eq!(
        (d(&g["output_tax"]), d(&g["input_tax"]), d(&g["net_payable"])),
        (dec!(120), dec!(0), dec!(120))
    );

    for bad in ["from=2026-06-01&to=2026-05-01", "from=1990-01-01&to=2026-05-01", "from=junk"] {
        app.fails("GET", &format!("/reports/dashboard?{bad}"), None, 422, "VALIDATION_FAILED").await;
    }
    for r in ["dashboard", "gst-summary", "receivables-aging"] {
        app.as_role("Cashier").await.fails("GET", &format!("/reports/{r}"), None, 403, "FORBIDDEN").await;
    }
    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    let v = other.get("/reports/dashboard?from=2026-05-01&to=2026-05-31").await;
    assert_eq!(
        (d(&v["net_sales"]), d(&v["collections"]), &v["top_products"]),
        (dec!(0), dec!(0), &json!([]))
    );
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn aging_positions_and_input_tax(pool: PgPool) {
    let (app, variant, customer) = setup(&pool).await;
    let today: NaiveDate = sqlx::query_scalar("SELECT (now() AT TIME ZONE 'Asia/Kolkata')::date")
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut tx = Db::new(pool.clone()).tenant(app.org).await.unwrap();
    for (late, taxable, settled) in [
        (-5, 100, 0),
        (0, 100, 12),
        (1, 200, 0),
        (30, 300, 0),
        (31, 400, 0),
        (61, 500, 0),
        (91, 600, 0),
        (400, 700, 784),
    ] {
        let due = today - Duration::days(late);
        invoice(
            &mut tx,
            &app,
            variant,
            Sale {
                customer,
                channel: "retail",
                date: due,
                due,
                qty: dec!(1),
                taxable: taxable.into(),
                settled: settled.into(),
            },
        )
        .await;
    }
    tx.commit().await.unwrap();
    let rows = app.get("/reports/receivables-aging").await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let bucket = |k: &str| d(&rows[0][k]);
    assert_eq!(
        ["current", "days_1_30", "days_31_60", "days_61_90", "days_over_90", "total"].map(bucket),
        [dec!(212), dec!(560), dec!(448), dec!(560), dec!(672), dec!(2452)]
    );
    let v = app.get("/reports/dashboard").await;
    assert_eq!(d(&v["overdue_receivables"]), dec!(2240));
    assert_eq!((&v["to"], v["from"].as_str().unwrap().ends_with("-01")), (&json!(today), true));

    let supplier = app.post("/suppliers", json!({"code": null, "name": "S", "contact_person": null, "phone": null, "email": null, "gstin": common::gstin("24"),
        "state_code": "24", "billing_address": null, "credit_days": 0, "status": null, "version": null})).await["id"].clone();
    let w = app.get("/warehouses").await[0]["id"].clone();
    app.post("/goods-receipts", json!({"purchase_order_id": null, "supplier_id": supplier, "warehouse_id": w, "supplier_invoice_no": "1",
        "supplier_invoice_date": "2026-01-01", "items": [{"variant_id": variant, "quantity": "1", "unit_cost": "100"}]})).await;
    let v = app.get("/reports/dashboard").await;
    assert_eq!((d(&v["payables"]), d(&v["receivables"])), (dec!(112), dec!(0)));
    assert_eq!(d(&app.get("/reports/gst-summary").await["input_tax"]), dec!(12));
}
