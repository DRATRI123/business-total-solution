mod common;
use common::TestApp;
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn d(v: &Value) -> Decimal {
    v.as_str().unwrap_or_else(|| panic!("not a decimal string: {v}")).parse().unwrap()
}

fn variant(id: Value, sku: &str, price: &str, cost: &str) -> Value {
    json!({"id": id, "sku": sku, "barcode": null, "name": "60 caps", "mrp": "250.00", "sale_price": price,
        "sale_price_includes_tax": true, "purchase_price": cost, "reorder_level": "5", "is_active": true})
}
fn product(name: &str, version: Value, variants: Vec<Value>) -> Value {
    json!({"category_id": null, "name": name, "brand": "Vaidya", "description": null, "hsn_code": "30049011",
        "gst_rate": "12", "unit": "bottle", "track_batches": false, "is_active": true, "version": version, "variants": variants})
}
fn path(kind: &str, v: &Value) -> String {
    format!("/{kind}/{}", v["id"].as_str().unwrap())
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn categories(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let a = app.post("/categories", json!({"name": "Ayurveda", "parent_id": null})).await;
    let b = app.post("/categories", json!({"name": "Capsules", "parent_id": a["id"]})).await;
    app.fails("POST", "/categories", Some(json!({"name": "Ayurveda", "parent_id": null})), 409, "DUPLICATE")
        .await;
    let e = app
        .fails(
            "PUT",
            &path("categories", &a),
            Some(json!({"name": "A", "parent_id": b["id"]})),
            422,
            "VALIDATION_FAILED",
        )
        .await;
    assert!(e["error"]["fields"]["parent_id"].is_string());
    app.fails(
        "PUT",
        &path("categories", &a),
        Some(json!({"name": "A", "parent_id": a["id"]})),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.put(&path("categories", &b), json!({"name": "Tablets", "parent_id": null})).await;
    assert_eq!(app.get("/categories").await.as_array().unwrap().len(), 2);
    app.as_role("Cashier")
        .await
        .fails("POST", "/categories", Some(json!({"name": "Z", "parent_id": null})), 403, "FORBIDDEN")
        .await;
    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other
        .fails(
            "PUT",
            &path("categories", &a),
            Some(json!({"name": "A", "parent_id": null})),
            404,
            "NOT_FOUND",
        )
        .await;
    other
        .fails("POST", "/categories", Some(json!({"name": "A", "parent_id": a["id"]})), 404, "NOT_FOUND")
        .await;
    let mut p = product("P", Value::Null, vec![variant(Value::Null, "S", "1", "1")]);
    p["category_id"] = a["id"].clone();
    other.fails("POST", "/products", Some(p), 404, "NOT_FOUND").await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn product_lifecycle(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let p = app
        .post(
            "/products",
            product("Ashwagandha", Value::Null, vec![variant(Value::Null, "ASH-60", "199.5", "80.25")]),
        )
        .await;
    assert_eq!((p["version"].as_i64(), p["variants"].as_array().unwrap().len()), (Some(1), 1));
    assert_eq!(app.get(&path("products", &p)).await, p);
    app.fails(
        "POST",
        "/products",
        Some(product("X", Value::Null, vec![variant(Value::Null, "ASH-60", "1", "1")])),
        409,
        "DUPLICATE",
    )
    .await;
    app.fails("POST", "/products", Some(product("X", Value::Null, vec![])), 422, "VALIDATION_FAILED").await;
    let mut bad = product("", Value::Null, vec![variant(Value::Null, "", "-1", "1.23456")]);
    bad["hsn_code"] = json!("12A");
    bad["gst_rate"] = json!("101");
    let e = app.fails("POST", "/products", Some(bad), 422, "VALIDATION_FAILED").await;
    for f in [
        "name",
        "hsn_code",
        "gst_rate",
        "variants[0].sku",
        "variants[0].sale_price",
        "variants[0].purchase_price",
    ] {
        assert!(e["error"]["fields"][f].is_string(), "{f}: {e}");
    }

    let first = p["variants"][0]["id"].clone();
    let body = product("Ashwagandha Gold", json!(1), vec![variant(Value::Null, "ASH-120", "350", "150")]);
    let p2 = app.put(&path("products", &p), body.clone()).await;
    assert_eq!(
        (p2["version"].as_i64(), p2["variants"].as_array().unwrap().len()),
        (Some(2), 2),
        "omitted variants stay"
    );
    assert_eq!(p2["variants"][0]["id"], first);
    app.fails("PUT", &path("products", &p), Some(body), 409, "VERSION_CONFLICT").await;
    app.fails(
        "PUT",
        &path("products", &p),
        Some(product("A", Value::Null, vec![])),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    let stranger = app
        .post("/products", product("Other", Value::Null, vec![variant(Value::Null, "OTH", "1", "1")]))
        .await;
    let body = product("A", json!(2), vec![variant(stranger["variants"][0]["id"].clone(), "Q", "1", "1")]);
    app.fails("PUT", &path("products", &p), Some(body), 404, "NOT_FOUND").await;

    let found = app.get("/products?q=ash-120").await;
    assert_eq!((found["total"].as_i64(), &found["items"][0]["id"]), (Some(1), &p["id"]));
    assert_eq!(app.get("/products").await["items"][0]["name"], "Other", "newest first");
    let off = {
        let mut b = product("Other", json!(1), vec![]);
        b["is_active"] = json!(false);
        app.put(&path("products", &stranger), b).await
    };
    assert_eq!(off["is_active"], false);
    assert_eq!(app.get("/products?active=false").await["total"], 1);

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("GET", &path("products", &p), None, 404, "NOT_FOUND").await;
    other.fails("PUT", &path("products", &p), Some(product("A", json!(2), vec![])), 404, "NOT_FOUND").await;
    assert_eq!(other.get("/products").await["total"], 0);
    other
        .post(
            "/products",
            product("Same SKU, other tenant", Value::Null, vec![variant(Value::Null, "ASH-60", "1", "1")]),
        )
        .await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn costs_are_hidden_and_survive_blind_edits(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let role = app
        .post(
            "/roles",
            json!({"name": "Catalogue editor", "permissions": ["products.read", "products.write"]}),
        )
        .await;
    let editor = app.as_role(role["name"].as_str().unwrap()).await;
    let p = app
        .post("/products", product("Triphala", Value::Null, vec![variant(Value::Null, "TRI", "100", "42.5")]))
        .await;
    let seen = editor.get(&path("products", &p)).await;
    assert_eq!(d(&seen["variants"][0]["purchase_price"]), dec!(0));
    assert_eq!(d(&editor.get("/products").await["items"][0]["variants"][0]["purchase_price"]), dec!(0));
    let edited = editor
        .put(
            &path("products", &p),
            product(
                "Triphala",
                json!(1),
                vec![
                    variant(p["variants"][0]["id"].clone(), "TRI", "110", "0"),
                    variant(Value::Null, "TRI-2", "210", "77"),
                ],
            ),
        )
        .await;
    assert_eq!(d(&edited["variants"][0]["purchase_price"]), dec!(0));
    let real = app.get(&path("products", &p)).await;
    assert_eq!(
        (d(&real["variants"][0]["purchase_price"]), d(&real["variants"][0]["sale_price"])),
        (dec!(42.5), dec!(110))
    );
    assert_eq!(d(&real["variants"][1]["purchase_price"]), dec!(77));
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn catalog_lists_only_sellable_items(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let mut a = variant(Value::Null, "B-1", "10", "1");
    a["barcode"] = json!("8901234567890");
    let mut hidden = variant(Value::Null, "B-2", "10", "1");
    hidden["is_active"] = json!(false);
    app.post("/products", product("Brahmi", Value::Null, vec![a, hidden])).await;
    app.post("/products", product("Amla", Value::Null, vec![variant(Value::Null, "A-1", "10", "1")])).await;
    let cashier = app.as_role("Cashier").await;
    let c = cashier.get("/catalog").await;
    let names: Vec<_> = c["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Amla 60 caps", "Brahmi 60 caps"]);
    assert_eq!(cashier.get("/catalog?barcode=8901234567890").await["items"][0]["sku"], "B-1");
    assert_eq!(cashier.get("/catalog?barcode=890").await["total"], 0);
    assert_eq!(cashier.get("/catalog?q=brahmi%2060").await["total"], 1);
    assert!(c["items"][0].get("purchase_price").is_none());
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn price_lists(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let p = app
        .post(
            "/products",
            product(
                "Neem",
                Value::Null,
                vec![variant(Value::Null, "N-1", "10", "1"), variant(Value::Null, "N-2", "10", "1")],
            ),
        )
        .await;
    let (v1, v2) = (&p["variants"][0]["id"], &p["variants"][1]["id"]);
    let list = |name: &str, channel: Value| json!({"name": name, "channel": channel, "prices_include_tax": false, "is_active": true});
    let l = app.post("/price-lists", list("Dealers", json!("dealer"))).await;
    assert_eq!((&l["channel"], l["item_count"].as_i64()), (&json!("dealer"), Some(0)));
    let e = app.fails("POST", "/price-lists", Some(list("Dealers", Value::Null)), 409, "DUPLICATE").await;
    assert!(e["error"]["message"].as_str().unwrap().contains("name"));
    let e =
        app.fails("POST", "/price-lists", Some(list("Dealers 2", json!("dealer"))), 409, "DUPLICATE").await;
    assert!(e["error"]["message"].as_str().unwrap().contains("channel"));
    app.fails("POST", "/price-lists", Some(list("B", json!("moon"))), 422, "VALIDATION_FAILED").await;

    let items_path = format!("{}/items", path("price-lists", &l));
    let item = |v: &Value, q: &str, price: &str| json!({"variant_id": v, "min_qty": q, "price": price});
    let set = app
        .put(&items_path, json!({"items": [item(v1, "1", "9"), item(v1, "10", "8"), item(v2, "1", "7")]}))
        .await;
    assert_eq!(set.as_array().unwrap().len(), 3);
    let kept = set[0]["id"].clone();
    let set = app.put(&items_path, json!({"items": [item(v1, "1.0", "9.5"), item(v2, "5", "6")]})).await;
    assert_eq!((set.as_array().unwrap().len(), &set[0]["id"], d(&set[0]["price"])), (2, &kept, dec!(9.5)));
    assert_eq!(app.get(&items_path).await, set);
    assert_eq!(app.get("/price-lists").await[0]["item_count"], 2);
    app.fails(
        "PUT",
        &items_path,
        Some(json!({"items": [item(v1, "1", "9"), item(v1, "1.000", "8")]})),
        422,
        "VALIDATION_FAILED",
    )
    .await;
    app.fails("PUT", &items_path, Some(json!({"items": [item(v1, "0", "9")]})), 422, "VALIDATION_FAILED")
        .await;
    app.fails(
        "PUT",
        &items_path,
        Some(json!({"items": [item(&json!(Uuid::now_v7()), "1", "9")]})),
        404,
        "NOT_FOUND",
    )
    .await;
    let mr = app.as_role("Medical Representative").await;
    mr.get(&items_path).await;
    mr.fails("PUT", &items_path, Some(json!({"items": []})), 403, "FORBIDDEN").await;
    let mut off = list("Dealers", json!("dealer"));
    off["is_active"] = json!(false);
    app.put(&path("price-lists", &l), off).await;
    app.post("/price-lists", list("Dealers 2", json!("dealer"))).await;

    let other = TestApp::register(app.router.clone(), pool, "other@example.com").await;
    other.fails("GET", &items_path, None, 404, "NOT_FOUND").await;
    other.fails("PUT", &path("price-lists", &l), Some(list("A", Value::Null)), 404, "NOT_FOUND").await;
    let theirs = other.post("/price-lists", list("Mine", Value::Null)).await;
    let cross = format!("{}/items", path("price-lists", &theirs));
    other.fails("PUT", &cross, Some(json!({"items": [item(v1, "1", "9")]})), 404, "NOT_FOUND").await;
}
