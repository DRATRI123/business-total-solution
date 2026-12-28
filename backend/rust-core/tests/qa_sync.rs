//! QA: hostile and damaged pushes. A mutation without a verdict stops a device's queue for good,
//! so every payload has to get one.
mod common;
mod sales_support;

use sales_support::{Shop, line};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn mutation(kind: &str, payload: &Value) -> Value {
    json!({"id": Uuid::now_v7(), "kind": kind, "payload": payload, "created_at": "2026-06-01T06:00:00Z"})
}

fn leaves(v: &Value, at: String, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => o.iter().for_each(|(k, v)| leaves(v, format!("{at}/{k}"), out)),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, v)| leaves(v, format!("{at}/{i}"), out)),
        _ => out.push(at),
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn every_damaged_payload_gets_a_verdict(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    shop.stock(v, None, "1000", "10").await;
    let c = shop.customer("C1", "24", None, 0).await;
    let till = shop.app.post("/sync/devices", json!({"name": "T"})).await;
    let code = till["code"].as_str().unwrap();
    let valid = [
        (
            "order.create",
            json!({"id": "ID", "channel": "mr", "customer_id": c, "warehouse_id": shop.warehouse, "notes": "n",
            "external_ref": null, "ordered_at": "2026-06-01T06:00:00Z", "items": [line(v, "1")]}),
        ),
        (
            "pos_sale.create",
            json!({"id": "ID", "customer_id": c, "items": [{"variant_id": v, "quantity": "1", "unit_price": "100",
            "price_includes_tax": false, "discount_percent": "0", "gst_rate": "12"}], "tenders": [{"method": "cash", "amount": "112", "reference": "r"}],
            "offline": {"device_id": till["id"], "invoice_no": "NO", "billed_at": "2026-06-01T06:00:00Z", "grand_total": "112"}}),
        ),
        (
            "payment.create",
            json!({"id": "ID", "direction": "in", "party_id": c, "method": "cash", "amount": "5", "reference": "r",
            "notes": "n", "paid_at": "2026-06-01T06:00:00Z", "allocations": []}),
        ),
        (
            "visit.create",
            json!({"id": "ID", "customer_id": c, "visited_at": "2026-06-01T06:00:00Z", "purpose": "p", "outcome": "o",
            "notes": "n", "latitude": "1", "longitude": "1", "next_visit_date": "2026-07-01", "order_id": null}),
        ),
        (
            "customer.create",
            json!({"id": "ID", "code": null, "name": "x", "customer_type": "doctor", "state_code": "24", "credit_days": 0,
            "credit_limit": null, "email": null, "phone": null, "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}),
        ),
    ];
    let bad = [
        Value::Null,
        json!(""),
        json!("\u{0}"),
        json!("a\u{0}b"),
        json!("x".repeat(20_000)),
        json!(-1),
        json!(1e300),
        json!([]),
        json!({}),
        json!("79228162514264337593543950335"),
        json!("0.0000000000000000000000000001"),
        json!("-262143-01-01T00:00:00Z"),
        json!("+262142-12-31T00:00:00Z"),
        json!("9999-12-31"),
        json!("-262143-01-01"),
        json!(Uuid::nil()),
        json!("+5"),
        json!("\u{1F600}\u{202E}"),
    ];
    let mut serial = 0;
    let mut stuck = vec![];
    for (kind, body) in &valid {
        let mut places = vec![];
        leaves(body, String::new(), &mut places);
        let mut batch = vec![];
        let fresh = |serial: &mut i32| {
            *serial += 1;
            let text = body.to_string().replace("\"ID\"", &format!("\"{}\"", Uuid::now_v7()));
            serde_json::from_str::<Value>(&text.replace("\"NO\"", &format!("\"{code}/26-27/{serial:06}\"")))
                .unwrap()
        };
        batch.push(("nothing".to_owned(), mutation(kind, &fresh(&mut serial))));
        for place in &places {
            for b in &bad {
                let mut p = fresh(&mut serial);
                *p.pointer_mut(place).unwrap() = b.clone();
                let shown: String = b.to_string().chars().take(40).collect();
                batch.push((format!("{place} = {shown}"), mutation(kind, &p)));
            }
        }
        for b in &bad {
            batch.push((format!("payload = {:.40}", b.to_string()), mutation(kind, b)));
        }
        for chunk in batch.chunks(60) {
            let list: Vec<_> = chunk.iter().map(|b| &b.1).collect();
            let got = shop.app.post("/sync/push", json!({"device_id": till["id"], "mutations": list})).await;
            let n = got["results"].as_array().unwrap().len();
            if n < chunk.len() {
                stuck.push(format!("{kind}: {}", chunk[n].0));
            }
            if chunk[0].0 == "nothing" {
                assert_eq!(got["results"][0]["status"], "applied", "{got}");
            }
        }
    }
    assert!(stuck.is_empty(), "no verdict, the queue behind it stops: {stuck:#?}");
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

/// Push checks permissions per mutation, and a till only exists inside its organization.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn pushes_need_the_same_permissions_as_the_routes(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let v = shop.product("A", "12", "100", false).await;
    let c = shop.customer("C1", "24", None, 0).await;
    let bodies = [
        (
            "order.create",
            json!({"id": Uuid::now_v7(), "channel": "mr", "customer_id": c, "items": [line(v, "1")]}),
            ["Sales Manager", "Medical Representative"].as_slice(),
        ),
        (
            "payment.create",
            json!({"id": Uuid::now_v7(), "direction": "in", "party_id": c, "method": "cash", "amount": "5"}),
            &["Medical Representative", "Accountant"],
        ),
        (
            "visit.create",
            json!({"id": Uuid::now_v7(), "customer_id": c, "visited_at": "2026-06-01T06:00:00Z", "purpose": "p"}),
            &["Sales Manager", "Medical Representative"],
        ),
        (
            "customer.create",
            json!({"id": Uuid::now_v7(), "name": "x", "customer_type": "doctor", "state_code": "24", "credit_days": 0,
            "email_opt_in": false, "sms_opt_in": false, "whatsapp_opt_in": false}),
            &["Sales Manager", "Medical Representative", "Accountant"],
        ),
    ];
    for role in ["Sales Manager", "Medical Representative", "Warehouse", "Accountant", "Cashier"] {
        let user = shop.app.as_role(role).await;
        for (kind, body, may) in &bodies {
            let mut body = body.clone();
            body["id"] = json!(Uuid::now_v7());
            let got = user
                .post("/sync/push", json!({"device_id": null, "mutations": [mutation(kind, &body)]}))
                .await;
            let r = &got["results"][0];
            assert_eq!(r["status"] == "applied", may.contains(&role), "{role} {kind}: {r}");
            assert!(r["status"] == "applied" || r["error_code"] == "FORBIDDEN", "{role} {kind}: {r}");
        }
    }
    // Paying out through a push needs the same second permission as online.
    let mr = shop.app.as_role("Medical Representative").await;
    let out =
        json!({"id": Uuid::now_v7(), "direction": "out", "party_id": c, "method": "cash", "amount": "5"});
    let got = mr
        .post("/sync/push", json!({"device_id": null, "mutations": [mutation("payment.create", &out)]}))
        .await;
    assert_eq!(got["results"][0]["error_code"], "FORBIDDEN");
}
