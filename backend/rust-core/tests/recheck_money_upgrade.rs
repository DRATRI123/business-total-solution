//! Third review: migration 0007 on a database with stock, sales and books made by the server at 0006.
mod common;
mod recheck_support;
mod sales_support;

use businessos_server::db::MIGRATOR;
use common::{PASSWORD, TestApp, gstin, router, send};
use recheck_support::Desk;
use rust_decimal::{Decimal, dec};
use sales_support::Shop;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn migrate(pool: &PgPool, versions: std::ops::RangeInclusive<i64>) {
    for m in MIGRATOR.iter().filter(|m| versions.contains(&m.version)) {
        let mut tx = pool.begin().await.unwrap();
        sqlx::raw_sql(m.sql.clone()).execute(&mut *tx).await.unwrap_or_else(|e| panic!("{}: {e}", m.version));
        tx.commit().await.unwrap();
    }
}

async fn at_0006(pool: PgPool) -> Shop {
    migrate(&pool, 1..=6).await;
    let body = json!({"organization_name": "Old", "state_code": "24", "gstin": gstin("24"),
        "full_name": "Owner", "email": "owner@example.com", "password": PASSWORD});
    let router = router(&pool);
    let req = axum::http::Request::post("/api/v1/auth/register").header("content-type", "application/json");
    let (status, _, v) = send(&router, req.body(body.to_string().into()).unwrap()).await;
    assert_eq!(status, 201, "{v}");
    let uuid = |v: &Value| v.as_str().unwrap().parse::<Uuid>().unwrap();
    Shop::over(TestApp {
        router,
        pool,
        token: v["access_token"].as_str().unwrap().into(),
        org: uuid(&v["me"]["organization"]["id"]),
        user: uuid(&v["me"]["user"]["id"]),
    })
    .await
}

/// A balance and the amount the old server had booked for it.
async fn old_stock(shop: &Shop, variant: Uuid, on_hand: &str, avg_cost: &str, booked: Decimal) {
    let mut tx = shop.tx().await;
    sqlx::query(
        "INSERT INTO stock_balances (id, organization_id, warehouse_id, variant_id, on_hand, avg_cost) VALUES ($1,$2,$3,$4,$5::numeric,$6::numeric)",
    )
    .bind(Uuid::now_v7()).bind(shop.app.org).bind(shop.warehouse).bind(variant).bind(on_hand).bind(avg_cost)
    .execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO stock_movements (id, organization_id, warehouse_id, variant_id, quantity, kind, unit_cost, ref_type, ref_id)
         VALUES ($1,$2,$3,$4,$5::numeric,'purchase',$6::numeric,'goods_receipt',$1)",
    )
    .bind(Uuid::now_v7()).bind(shop.app.org).bind(shop.warehouse).bind(variant).bind(on_hand).bind(avg_cost)
    .execute(&mut *tx).await.unwrap();
    // Written directly: ledger::post needs 0007.
    let entry = Uuid::now_v7();
    let date = businessos_server::kernel::today(&mut tx).await.unwrap();
    sqlx::query("INSERT INTO journal_entries (id, organization_id, entry_date, ref_type, ref_id, narration, created_by) VALUES ($1,$2,$3,'goods_receipt',$1,'x',$4)")
        .bind(entry).bind(shop.app.org).bind(date).bind(shop.app.user).execute(&mut *tx).await.unwrap();
    for (code, dr, cr) in [("1200", booked, dec!(0)), ("3000", dec!(0), booked)] {
        if booked.is_zero() {
            break;
        }
        sqlx::query("INSERT INTO journal_lines (id, organization_id, entry_id, account_id, debit, credit) SELECT $1,$2,$3,id,$4,$5 FROM accounts WHERE code = $6")
            .bind(Uuid::now_v7()).bind(shop.app.org).bind(entry).bind(dr).bind(cr).bind(code).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
}

async fn difference(shop: &Shop) -> Decimal {
    let value: Decimal = sqlx::query_scalar("SELECT coalesce(sum(value), 0) FROM stock_balances")
        .fetch_one(&mut *shop.tx().await)
        .await
        .unwrap();
    shop.balance("1200", None).await - value
}

/// The old server received 1000 at 1.00 and 2000 at 1.10: 3200.00 booked, 3000 at an average of 1.0667 on the shelf.
#[sqlx::test(migrations = false)]
async fn a_difference_from_before_is_reported(pool: PgPool) {
    let shop = at_0006(pool.clone()).await;
    let a = shop.product("A", "0", "20", false).await;
    old_stock(&shop, a, "3000", "1.0667", dec!(3200)).await;
    migrate(&pool, 7..=8).await;
    assert_eq!(difference(&shop).await, dec!(-0.10));
    let reported: (Decimal, Decimal) = sqlx::query_as(
        "SELECT (details->>'inventory_account')::numeric, (details->>'stock_value')::numeric FROM audit_log
         WHERE action = 'stock_value.differs_from_books'",
    )
    .fetch_one(&mut *shop.tx().await)
    .await
    .unwrap();
    assert_eq!(reported, (dec!(3200), dec!(3200.10)));
}

/// Whatever difference there was, new documents add nothing to it, also on shelves that were below zero.
#[sqlx::test(migrations = false)]
async fn the_difference_does_not_grow(pool: PgPool) {
    let shop = at_0006(pool.clone()).await;
    let [a, b] = [shop.product("A", "0", "20", false).await, shop.product("B", "0", "20", false).await];
    old_stock(&shop, a, "3000", "1.0667", dec!(3200)).await;
    old_stock(&shop, b, "-5", "0", dec!(0)).await;
    migrate(&pool, 7..=8).await;
    let before = difference(&shop).await;
    let till = shop.app.post("/sync/devices", json!({"name": "Till"})).await;
    let s = json!({"name": "S", "state_code": "24", "gstin": gstin("24"), "credit_days": 0});
    let supplier = shop.app.post("/suppliers", s).await["id"].clone();
    let other = shop.warehouse;
    let k = Desk { shop, till, supplier, other, serial: 0.into() };
    let i = k.sell(a, "0.333").await;
    k.sell(a, "2999.667").await;
    k.sell(a, "4").await;
    k.receive(b, None, "10", "12").await;
    k.receive(a, None, "7", "1.3333").await;
    k.give_back(&i, 0, dec!(0.333)).await;
    assert_eq!(difference(&k.shop).await, before);
    k.app().assert_books_consistent().await;
    let owed = k.shop.count("SELECT count(*) FROM stock_cost_corrections WHERE amount = 60").await;
    assert_eq!(owed, 1, "the 5 sold before the upgrade cost 60");
}

/// Row security and triggers are as strict after 0008 as before it, on every table.
#[sqlx::test(migrations = false)]
async fn guards_are_back_after_the_upgrade(pool: PgPool) {
    const RLS: &str = "SELECT string_agg(format('%s %s %s', relname, relrowsecurity, relforcerowsecurity), ';' ORDER BY relname)
        FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'r' AND relname NOT IN ('stock_cost_corrections', 'stock_shortfalls')";
    const TRIGGERS: &str = "SELECT string_agg(format('%s %s %s', tgrelid::regclass, tgname, tgenabled), ';' ORDER BY tgrelid::regclass::text, tgname)
        FROM pg_trigger WHERE NOT tgisinternal AND tgrelid::regclass::text NOT IN ('stock_cost_corrections', 'stock_shortfalls')";
    let shop = at_0006(pool.clone()).await;
    let read = async |sql: &'static str| sqlx::query_scalar::<_, String>(sql).fetch_one(&pool).await.unwrap();
    let before = (read(RLS).await, read(TRIGGERS).await);
    migrate(&pool, 7..=8).await;
    assert_eq!((read(RLS).await, read(TRIGGERS).await), before);
    let open: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class WHERE relname IN ('stock_cost_corrections', 'stock_shortfalls') AND NOT (relrowsecurity AND relforcerowsecurity)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(open, 0);
    let mut tx = shop.tx().await;
    assert!(sqlx::query("UPDATE audit_log SET action = 'x'").execute(&mut *tx).await.is_err());
}
