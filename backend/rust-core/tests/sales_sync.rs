mod common;
mod sales_support;
use std::time::Duration;

use businessos_domain::numbering::{document_no, fiscal_year};
use common::TestApp;
use rust_decimal::dec;
use sales_support::{Shop, d, id, line, order};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn mutation(kind: &str, payload: Value) -> Value {
    json!({"id": Uuid::now_v7(), "kind": kind, "payload": payload, "created_at": "2026-06-01T10:00:00Z"})
}
fn with_id(mut v: Value) -> Value {
    v["id"] = json!(Uuid::now_v7());
    v
}
async fn push(app: &TestApp, mutations: &[Value]) -> Vec<Value> {
    app.post("/sync/push", json!({"device_id": null, "mutations": mutations})).await["results"]
        .as_array()
        .unwrap()
        .clone()
}
fn codes(results: &[Value]) -> Vec<&str> {
    results
        .iter()
        .map(|r| r["error_code"].as_str().unwrap_or_else(|| r["status"].as_str().unwrap()))
        .collect()
}
fn new_customer(name: &str) -> Value {
    with_id(
        json!({"name": name, "customer_type": "retailer", "state_code": "24", "credit_days": 45, "credit_limit": "90000",
        "email_opt_in": true, "sms_opt_in": false, "whatsapp_opt_in": false, "phone": "98250 12345"}),
    )
}
fn visit(customer: Uuid) -> Value {
    with_id(json!({"customer_id": customer, "visited_at": "2026-06-01T10:00:00Z", "purpose": "Detailing"}))
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_field_day_is_applied_in_order_and_once(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Tonic", "12", "100", false).await;
    let mr = shop.app.as_role("Medical Representative").await;
    let customer = new_customer("New Chemist");
    let c = id(&customer["id"]);
    let o = with_id(order(c, vec![line(a, "2")]));
    let mut v = visit(c);
    v["order_id"] = o["id"].clone();
    v["latitude"] = json!("23.0225051");
    v["longitude"] = json!("72.5713621");
    let pay = with_id(json!({"direction": "in", "party_id": c, "method": "cash", "amount": "50"}));
    let batch = [
        mutation("customer.create", customer),
        mutation("order.create", o.clone()),
        mutation("visit.create", v),
        mutation("payment.create", pay),
    ];
    let r = push(&mr, &batch).await;
    assert_eq!(codes(&r), ["applied"; 4], "{r:?}");
    assert_eq!(r[0]["document_no"], "C00001");
    assert_eq!((r[1]["record_id"].clone(), r[1]["document_no"].is_string()), (o["id"].clone(), true));
    assert_eq!((d(&r[1]["grand_total"]), r[3]["grand_total"].is_null()), (dec!(224), true));
    assert_eq!(push(&mr, &batch).await, r);
    let sql = "SELECT (SELECT count(*) FROM sales_orders) + 10 * (SELECT count(*) FROM visits) + 100 * (SELECT count(*) FROM payments)";
    assert_eq!(shop.count(sql).await, 111);
    // Without orders.override_credit the credit terms are ignored.
    let none = "SELECT count(*) FROM parties WHERE code = 'C00001' AND credit_limit = 0 AND credit_days = 0 AND status = 'approved'";
    assert_eq!(shop.count(none).await, 1);
    let visits = mr.get(&format!("/visits?customer_id={c}")).await;
    assert_eq!((visits["total"].as_i64(), d(&visits["items"][0]["latitude"])), (Some(1), dec!(23.022505)));

    // The same record under a new mutation id, and a mutation id taken from somebody else.
    let dup = push(&mr, &[mutation("order.create", o)]).await;
    assert_eq!(codes(&dup), ["DUPLICATE"]);
    let mr2 = shop.app.as_role("Medical Representative").await;
    let stolen = push(&mr2, &batch[..1]).await;
    assert_eq!(codes(&stolen), ["IDEMPOTENCY_MISMATCH"]);
    assert!(stolen[0]["record_id"].is_null() && stolen[0]["document_no"].is_null());
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_pushes_apply_once(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let batch = [
        mutation(
            "payment.create",
            with_id(json!({"direction": "in", "party_id": c, "method": "cash", "amount": "50"})),
        ),
        mutation(
            "payment.create",
            with_id(json!({"direction": "in", "party_id": c, "method": "cash", "amount": "0"})),
        ),
    ];
    let (x, y, z) = tokio::join!(push(&shop.app, &batch), push(&shop.app, &batch), push(&shop.app, &batch));
    assert_eq!(codes(&x), ["applied", "VALIDATION_FAILED"]);
    assert!(x == y && y == z);
    assert_eq!(shop.balance("1100", Some(c)).await, dec!(-50));
    assert_eq!(shop.count("SELECT count(*) FROM sync_mutations").await, 2);
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn rejections_have_no_effect_and_wait_for_a_person(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let c = shop.customer("Medico", "24", None, 0).await;
    let mr = app.as_role("Medical Representative").await;
    let mut nul = visit(c);
    nul["purpose"] = json!("bad\u{0}text");
    let mut old = mutation("visit.create", visit(c));
    old["created_at"] = json!("-200000-01-01T00:00:00Z");
    let mut stale = visit(c);
    stale["visited_at"] = json!("+200000-01-01T00:00:00Z");
    let no_id = json!({"customer_id": c, "visited_at": "2026-06-01T10:00:00Z", "purpose": "x"});
    let sale = json!({"id": Uuid::now_v7(), "items": [], "tenders": []});
    let batch = [
        mutation("visit.create", nul),
        mutation("visit.create", stale),
        mutation("visit.create", no_id),
        mutation("visit.create", visit(Uuid::now_v7())),
        mutation("order.create", json!({"nonsense": true})),
        mutation("pos_sale.create", sale.clone()),
        mutation(
            "payment.create",
            with_id(json!({"direction": "out", "party_id": c, "method": "cash", "amount": "5"})),
        ),
        old,
    ];
    let r = push(&mr, &batch).await;
    let invalid = "VALIDATION_FAILED";
    assert_eq!(
        codes(&r),
        [invalid, invalid, invalid, "NOT_FOUND", invalid, invalid, "FORBIDDEN", "applied"],
        "{r:?}"
    );
    let cashier = app.as_role("Cashier").await;
    assert_eq!(
        codes(&push(&cashier, &[mutation("customer.create", new_customer("X"))]).await),
        ["FORBIDDEN"]
    );
    assert_eq!(shop.count("SELECT count(*) FROM visits").await, 1);

    mr.fails("GET", "/sync/rejected", None, 403, "FORBIDDEN").await;
    let list = app.get("/sync/rejected?per_page=5").await;
    assert_eq!((list["total"].as_i64(), list["items"].as_array().unwrap().len()), (Some(8), 5));
    let path = format!("/sync/rejected/{}/resolve", id(&batch[0]["id"]));
    app.fails("POST", &path, Some(json!({"note": " "})), 422, "VALIDATION_FAILED").await;
    let (status, _) = app.call("POST", &path, None, Some(json!({"note": "entered again"}))).await;
    assert_eq!(status, 204);
    app.fails("POST", &path, Some(json!({"note": "again"})), 404, "NOT_FOUND").await;
    assert_eq!(app.get("/sync/rejected").await["total"], 7);
    assert_eq!(codes(&push(&mr, &batch[..1]).await), [invalid]);

    let many = vec![mutation("visit.create", json!({})); 101];
    app.fails("POST", "/sync/push", Some(json!({"device_id": null, "mutations": many})), 422, invalid).await;
    let ghost = json!({"device_id": Uuid::now_v7(), "mutations": []});
    app.fails("POST", "/sync/push", Some(ghost), 404, "NOT_FOUND").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn transient_failure_stops_the_batch_without_a_verdict(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let pay = with_id(json!({"direction": "in", "party_id": c, "method": "cash", "amount": "50"}));
    let batch = [
        mutation("visit.create", visit(c)),
        mutation("payment.create", pay),
        mutation("visit.create", visit(c)),
    ];
    let mut tx = shop.tx().await;
    sqlx::query("SELECT 1 FROM parties WHERE id = $1 FOR NO KEY UPDATE")
        .bind(c)
        .execute(&mut *tx)
        .await
        .unwrap();
    // The payment gives up after the 10 second lock timeout.
    assert_eq!(codes(&push(&shop.app, &batch).await), ["applied"]);
    tx.rollback().await.unwrap();
    assert_eq!(shop.count("SELECT count(*) FROM sync_mutations").await, 1);
    assert_eq!(codes(&push(&shop.app, &batch).await), ["applied"; 3]);
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn offline_bills_through_sync(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Balm", "18", "118", true).await;
    let cashier = shop.app.as_role("Cashier").await;
    let till = cashier.post("/sync/devices", json!({"name": "Counter 1"})).await;
    let second = cashier.post("/sync/devices", json!({"name": "Counter 2"})).await;
    assert_eq!(second["code"], "P02");
    let day = chrono::Utc::now().date_naive() - chrono::Duration::days(2);
    let no = document_no("P01", day, 1);
    let bill = |total: &str| {
        let item = json!({"variant_id": a, "quantity": "1", "unit_price": "110", "price_includes_tax": true});
        let offline = json!({"device_id": till["id"], "invoice_no": no, "billed_at": format!("{day}T10:00:00Z"), "grand_total": total});
        mutation(
            "pos_sale.create",
            with_id(
                json!({"items": [item], "tenders": [{"method": "cash", "amount": total}], "offline": offline}),
            ),
        )
    };
    // The client retries a refused bill under a new mutation id, keeping its record id and number.
    let refused = bill("111");
    let mut good = mutation("pos_sale.create", refused["payload"].clone());
    good["payload"]["offline"]["grand_total"] = json!("110");
    good["payload"]["tenders"][0]["amount"] = json!("110");
    let body = json!({"device_id": till["id"], "mutations": [refused, good, bill("110")]});
    let r = cashier.post("/sync/push", body.clone()).await;
    let results = r["results"].as_array().unwrap();
    assert_eq!(codes(results), ["VALIDATION_FAILED", "applied", "DUPLICATE"]);
    assert_eq!(results[1]["warnings"].as_array().unwrap().len(), 2);
    assert_eq!((&results[1]["document_no"], d(&results[1]["grand_total"])), (&json!(no), dec!(110)));
    assert_eq!(cashier.post("/sync/push", body).await, r);
    cashier.get(&format!("/invoices/{}", id(&good["payload"]["id"]))).await;
    let devices = cashier.get("/sync/devices").await;
    let mut tx = shop.tx().await;
    let year = fiscal_year(businessos_server::kernel::today(&mut tx).await.unwrap());
    assert_eq!(devices[0]["fiscal_year"], json!(year));
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn customers_created_offline_follow_the_credit_rules(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let mr = shop.app.as_role("Medical Representative").await;
    let mut dealer = new_customer("Dealer");
    dealer["customer_type"] = json!("dealer");
    dealer["status"] = json!("approved");
    let mut bad = new_customer("Bad");
    bad["gstin"] = json!("27AAPFU0939F1ZV");
    let mut coded = new_customer("Coded");
    coded["code"] = json!("C00041");
    let mut taken = new_customer("Taken");
    taken["code"] = json!("C00041");
    let batch: Vec<_> = [dealer.clone(), bad, coded, taken, new_customer("Next")]
        .into_iter()
        .map(|c| mutation("customer.create", c))
        .collect();
    let r = push(&mr, &batch).await;
    assert_eq!(codes(&r), ["applied", "VALIDATION_FAILED", "applied", "DUPLICATE", "applied"]);
    assert_eq!(
        (r[0]["document_no"].as_str(), r[4]["document_no"].as_str()),
        (Some("C00001"), Some("C00002"))
    );
    let pending =
        "SELECT count(*) FROM parties WHERE name = 'Dealer' AND status = 'pending' AND credit_limit = 0";
    assert_eq!(shop.count(pending).await, 1);

    let mut trusted = new_customer("Trusted");
    trusted["customer_type"] = json!("dealer");
    assert_eq!(codes(&push(&shop.app, &[mutation("customer.create", trusted)]).await), ["applied"]);
    let kept = "SELECT count(*) FROM parties WHERE name = 'Trusted' AND status = 'approved' AND credit_limit = 90000 AND credit_days = 45";
    assert_eq!(shop.count(kept).await, 1);
}

/// The feed only shows transactions older than every running one in the whole cluster, so with
/// other tests running a change can take a moment to appear.
async fn pull_until(
    app: &TestApp,
    cursor: &str,
    limit: i64,
    done: impl Fn(&[Value]) -> bool,
) -> (String, Vec<Value>, usize) {
    let (mut cursor, mut all, mut pages) = (cursor.to_owned(), Vec::new(), 0);
    for _ in 0..600 {
        let q = if cursor.is_empty() { String::new() } else { format!("&cursor={cursor}") };
        let page = app.get(&format!("/sync/pull?limit={limit}{q}")).await;
        cursor = page["cursor"].as_str().unwrap().to_owned();
        let changes = page["changes"].as_array().unwrap();
        assert!(changes.len() as i64 <= limit);
        pages += !changes.is_empty() as usize;
        all.extend(changes.iter().cloned());
        if page["has_more"] == false {
            if done(&all) {
                return (cursor, all, pages);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    panic!("the change never appeared: {all:?}");
}
fn has(changes: &[Value], entity: &str, id: Uuid) -> bool {
    changes.iter().any(|c| c["entity"] == entity && c["id"] == json!(id))
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn pull_pages_dedupes_and_respects_permissions(pool: PgPool) {
    let shop = Shop::new(pool.clone()).await;
    let app = &shop.app;
    let mut variants = vec![];
    for n in 0..5 {
        variants.push(shop.product(&format!("Item {n}"), "5", "10", true).await);
    }
    let c = shop.customer("Medico", "24", Some("10"), 0).await;
    let (list, item) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = shop.tx().await;
    sqlx::query("INSERT INTO price_lists (id, organization_id, name, channel) VALUES ($1,$2,'Mr','mr')")
        .bind(list)
        .bind(app.org)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO price_list_items (id, organization_id, price_list_id, variant_id, price) VALUES ($1,$2,$3,$4,9)")
        .bind(item).bind(app.org).bind(list).bind(variants[0]).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let (cursor, all, pages) = pull_until(app, "", 2, |all| has(all, "price_list_item", item)).await;
    assert!(pages >= 5, "{pages}");
    for v in &variants {
        assert!(has(&all, "catalog_item", *v));
    }
    let find = |entity: &str, id: Uuid| {
        all.iter().rfind(|x| x["entity"] == entity && x["id"] == json!(id)).unwrap()["data"].clone()
    };
    assert_eq!(find("catalog_item", variants[0])["name"], "Item 0");
    let medico = find("customer", c);
    assert_eq!(
        (medico["code"].as_str(), d(&medico["credit_limit"]), d(&medico["outstanding"])),
        (Some("Medico"), dec!(10), dec!(0))
    );
    assert_eq!(
        (find("price_list", list)["channel"].as_str(), find("price_list", list)["item_count"].as_i64()),
        (Some("mr"), Some(1))
    );
    assert_eq!(d(&find("price_list_item", item)["price"]), dec!(9));
    assert_eq!(find("warehouse", shop.warehouse)["code"], "MAIN");
    let idle = app.get(&format!("/sync/pull?cursor={cursor}")).await;
    assert_eq!(
        (idle["changes"].as_array().unwrap().len(), idle["cursor"].as_str()),
        (0, Some(cursor.as_str()))
    );

    // Three edits of one record in a page are one change with the latest data; deletes have no data.
    for sql in [
        "UPDATE product_variants SET sale_price = 11 WHERE id = $1",
        "UPDATE product_variants SET sale_price = 12 WHERE id = $1",
        "UPDATE product_variants SET sale_price = 13 WHERE id = $1",
    ] {
        shop.sql(sql, variants[0]).await;
    }
    shop.sql("DELETE FROM price_lists WHERE id = $1", list).await;
    // Wait until everything is visible, then read it again as one page.
    pull_until(app, &cursor, 100, |all| has(all, "price_list", list)).await;
    let page = app.get(&format!("/sync/pull?cursor={cursor}")).await;
    let changes = page["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 3, "{changes:?}");
    assert_eq!(d(&changes[0]["data"]["sale_price"]), dec!(13));
    assert!(changes[1..].iter().all(|c| c["deleted"] == true && c["data"].is_null()), "{changes:?}");

    // A running transaction with an older id holds back later changes instead of being skipped.
    let mut slow = shop.tx().await;
    sqlx::query("UPDATE product_variants SET sale_price = 1 WHERE id = $1")
        .bind(variants[1])
        .execute(&mut *slow)
        .await
        .unwrap();
    shop.sql("UPDATE product_variants SET sale_price = 2 WHERE id = $1", variants[2]).await;
    let end = page["cursor"].as_str().unwrap();
    assert_eq!(app.get(&format!("/sync/pull?cursor={end}")).await["changes"], json!([]));
    slow.commit().await.unwrap();
    let (_, late, _) = pull_until(app, end, 100, |all| has(all, "catalog_item", variants[2])).await;
    assert!(has(&late, "catalog_item", variants[1]));

    let accountant = app.as_role("Accountant").await;
    let seen = accountant.get("/sync/pull?limit=1000").await;
    let entities: std::collections::BTreeSet<_> = seen["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["entity"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(entities.into_iter().collect::<Vec<_>>(), ["catalog_item", "customer"]);

    let rival = TestApp::register(app.router.clone(), pool, "rival@example.com").await;
    let theirs = rival.get("/sync/pull").await;
    assert!(!has(theirs["changes"].as_array().unwrap(), "customer", c));
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn cursors_are_checked_and_reset_after_a_restore(pool: PgPool) {
    let shop = Shop::new(pool.clone()).await;
    let app = &shop.app;
    let (cursor, ..) = pull_until(app, "", 100, |all| has(all, "warehouse", shop.warehouse)).await;
    for bad in ["x", "1:2", "a:1:2", "", &cursor[1..], &format!("{cursor}:1"), &format!("{cursor}x")] {
        app.fails("GET", &format!("/sync/pull?cursor={bad}"), None, 422, "VALIDATION_FAILED").await;
    }
    app.get(&format!("/sync/pull?cursor={cursor}")).await;

    // What sync_begin_new_epoch() does; it runs as superuser, so this role has to name the tenant.
    let mut tx = shop.tx().await;
    sqlx::query("SELECT sync_begin_new_epoch()").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    app.fails("GET", &format!("/sync/pull?cursor={cursor}"), None, 409, "SYNC_RESET").await;
    app.fails("GET", "/sync/pull?cursor=x", None, 422, "VALIDATION_FAILED").await;
    let (fresh, all, _) = pull_until(app, "", 1, |all| has(all, "warehouse", shop.warehouse)).await;
    assert!(has(&all, "customer", shop.walk_in().await));
    assert_ne!(fresh.split(':').next(), cursor.split(':').next());
    app.get(&format!("/sync/pull?cursor={fresh}")).await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn stock_levels_devices_and_visits(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "10", true).await;
    shop.stock(a, Some(("A", "2090-01-01")), "5", "1").await;
    shop.stock(a, Some(("B", "2020-01-01")), "7", "1").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    shop.approved(c, vec![line(a, "2")]).await;
    let levels = app.get(&format!("/sync/stock?warehouse_id={}", shop.warehouse)).await;
    assert_eq!((levels.as_array().unwrap().len(), d(&levels[0]["available"])), (1, dec!(3)));
    assert_eq!(app.get(&format!("/sync/stock?warehouse_id={}", Uuid::now_v7())).await, json!([]));

    let (_, d1) =
        app.call("POST", "/sync/devices", Some("device-key-1"), Some(json!({"name": "Till"}))).await;
    let (_, d2) =
        app.call("POST", "/sync/devices", Some("device-key-1"), Some(json!({"name": "Till"}))).await;
    assert_eq!((&d1, d1["code"].as_str()), (&d2, Some("P01")));
    let bad = json!({"name": "Till", "warehouse_id": Uuid::now_v7()});
    app.fails("POST", "/sync/devices", Some(bad), 422, "VALIDATION_FAILED").await;

    let path = format!("/sync/devices/{}", id(&d1["id"]));
    let body = |w: Value, active: bool| json!({"name": " Front ", "warehouse_id": w, "is_active": active});
    let changed = app.put(&path, body(json!(shop.warehouse), false)).await;
    assert_eq!(
        (&changed["name"], &changed["code"], &changed["warehouse_id"], &changed["is_active"]),
        (&json!("Front"), &json!("P01"), &json!(shop.warehouse), &json!(false))
    );
    assert_eq!(app.get("/sync/devices").await[0], changed);
    app.fails("PUT", &path, Some(body(json!(Uuid::now_v7()), true)), 422, "VALIDATION_FAILED").await;
    let cashier = app.as_role("Cashier").await;
    cashier.fails("PUT", &path, Some(body(Value::Null, true)), 403, "FORBIDDEN").await;
    let other = TestApp::register(app.router.clone(), app.pool.clone(), "other@example.com").await;
    other.fails("PUT", &path, Some(body(Value::Null, true)), 404, "NOT_FOUND").await;

    let mr = app.as_role("Medical Representative").await;
    let mr2 = app.as_role("Medical Representative").await;
    mr.fails("GET", "/sync/devices", None, 403, "FORBIDDEN").await;
    let v = visit(c);
    assert_eq!(mr.post("/visits", v.clone()).await, mr.post("/visits", v).await);
    assert_eq!(mr.get("/visits?from=2026-06-01&to=2026-06-01").await["total"], 1);
    assert_eq!(mr2.get("/visits").await["total"], 0);
    assert_eq!(mr2.get(&format!("/visits?user_id={}", mr.user)).await["total"], 0);
    assert_eq!(app.get("/visits").await["total"], 1);
    let mut far = visit(c);
    far["latitude"] = json!("91");
    far["longitude"] = json!("1");
    mr.fails("POST", "/visits", Some(far), 422, "VALIDATION_FAILED").await;
    let mut hidden = visit(c);
    hidden["order_id"] = shop.order(c, vec![line(a, "1")]).await["id"].clone();
    mr.fails("POST", "/visits", Some(hidden), 404, "NOT_FOUND").await;
    let warehouse = app.as_role("Warehouse").await;
    warehouse.fails("GET", "/visits", None, 403, "FORBIDDEN").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn refused_records_can_be_sent_again(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let a = shop.product("Tonic", "0", "100", false).await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let mr = shop.app.as_role("Medical Representative").await;
    let send = async |kind: &str, bad: Value, good: Value| {
        assert_eq!(bad["id"], good["id"]);
        let r = push(&mr, &[mutation(kind, bad), mutation(kind, good.clone())]).await;
        assert_ne!(r[0]["status"], "applied", "{r:?}");
        assert_eq!((r[1]["status"].as_str(), &r[1]["record_id"]), (Some("applied"), &good["id"]), "{r:?}");
    };
    let good = with_id(order(c, vec![line(a, "1")]));
    let mut bad = good.clone();
    bad["items"][0]["discount_percent"] = json!("5");
    send("order.create", bad, good).await;
    let good = with_id(json!({"direction": "in", "party_id": c, "method": "cash", "amount": "5"}));
    let mut bad = good.clone();
    bad["amount"] = json!("0");
    send("payment.create", bad, good).await;
    let good = new_customer("Again");
    let mut bad = good.clone();
    bad["phone"] = json!("12");
    send("customer.create", bad, good).await;
    let good = visit(c);
    let mut bad = good.clone();
    bad["purpose"] = json!("");
    send("visit.create", bad, good).await;
    shop.app.assert_books_consistent().await;
    shop.app.assert_stock_value_booked().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn pulled_customers_carry_the_current_balance(pool: PgPool) {
    let shop = Shop::new(pool).await;
    let app = &shop.app;
    let a = shop.product("Tonic", "0", "100", false).await;
    shop.stock(a, None, "5", "10").await;
    let c = shop.customer("Medico", "24", None, 0).await;
    let (cursor, ..) = pull_until(app, "", 100, |all| has(all, "customer", c)).await;
    shop.invoiced(c, vec![line(a, "3")]).await;
    app.post("/payments", json!({"direction": "in", "party_id": c, "method": "cash", "amount": "120"})).await;
    let balance = |all: &[Value]| {
        all.iter()
            .rfind(|x| x["entity"] == "customer" && x["id"] == json!(c))
            .map(|x| d(&x["data"]["outstanding"]))
    };
    pull_until(app, &cursor, 100, |all| balance(all) == Some(dec!(180))).await;
}
