mod common;
use businessos_contracts::inventory::MovementKind;
use businessos_server::{
    auth::Session,
    db::{Db, Tx},
    kernel::{
        ledger::{self, Account},
        numbering,
        stock::{self, Source, StockKey},
    },
};
use common::TestApp;
use rust_decimal::{Decimal, dec};
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    app: TestApp,
    db: Db,
    s: Session,
    warehouse: Uuid,
    variant: Uuid,
}

async fn fixture(pool: PgPool) -> Fx {
    let app = TestApp::new(pool.clone()).await;
    let db = Db::new(pool);
    let s = Session { org_id: app.org, user_id: app.user, territory_id: None, permissions: vec!["*".into()] };
    let (product, variant) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = db.tenant(app.org).await.unwrap();
    sqlx::query("INSERT INTO products (id, organization_id, name, gst_rate, track_batches) VALUES ($1,$2,'Chyawanprash',5,true)")
        .bind(product).bind(app.org).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO product_variants (id, organization_id, product_id, sku, sale_price) VALUES ($1,$2,$3,'CP-1',100)")
        .bind(variant).bind(app.org).bind(product).execute(&mut *tx).await.unwrap();
    let warehouse = sqlx::query_scalar("SELECT id FROM warehouses").fetch_one(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    Fx { app, db, s, warehouse, variant }
}

fn src(kind: MovementKind) -> Source<'static> {
    Source { kind, ref_type: "test", ref_id: Uuid::now_v7(), reason: None }
}

impl Fx {
    async fn tx(&self) -> Tx {
        self.db.tenant(self.s.org_id).await.unwrap()
    }
    async fn batch(&self, no: &str, expiry: &str, qty: Decimal, cost: Decimal) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.tx().await;
        sqlx::query("INSERT INTO batches (id, organization_id, variant_id, batch_no, expiry_date) VALUES ($1,$2,$3,$4,$5::date)")
            .bind(id).bind(self.s.org_id).bind(self.variant).bind(no).bind(expiry).execute(&mut *tx).await.unwrap();
        stock::receive(&mut tx, &self.s, self.key(Some(id)), qty, qty * cost, src(MovementKind::Purchase))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }
    fn key(&self, batch_id: Option<Uuid>) -> StockKey {
        StockKey { warehouse_id: self.warehouse, variant_id: self.variant, batch_id }
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn fefo_issue_average_cost_and_offline_shortfall(pool: PgPool) {
    let f = fixture(pool).await;
    let today = "2026-06-01".parse().unwrap();
    let late = f.batch("L", "2028-01-01", dec!(10), dec!(50)).await;
    let soon = f.batch("S", "2027-01-01", dec!(4), dec!(40)).await;
    f.batch("X", "2026-05-31", dec!(100), dec!(1)).await;
    let mut tx = f.tx().await;
    stock::receive(&mut tx, &f.s, f.key(Some(late)), dec!(10), dec!(600), src(MovementKind::Purchase))
        .await
        .unwrap();
    let mut warn = vec![];
    let got = stock::issue_fefo(
        &mut tx,
        &f.s,
        f.warehouse,
        &[(f.variant, dec!(6))],
        today,
        false,
        src(MovementKind::Sale),
        &mut warn,
    )
    .await
    .unwrap();
    let got: Vec<_> = got[0].iter().map(|i| (i.batch_id.unwrap(), i.quantity, i.cost)).collect();
    assert_eq!(got, vec![(soon, dec!(4), dec!(160)), (late, dec!(2), dec!(110))]);

    let err = stock::issue_fefo(
        &mut tx,
        &f.s,
        f.warehouse,
        &[(f.variant, dec!(19))],
        today,
        false,
        src(MovementKind::Sale),
        &mut warn,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "INSUFFICIENT_STOCK");
    let got = stock::issue_fefo(
        &mut tx,
        &f.s,
        f.warehouse,
        &[(f.variant, dec!(20))],
        today,
        true,
        src(MovementKind::Sale),
        &mut warn,
    )
    .await
    .unwrap();
    assert_eq!(got[0].iter().map(|i| i.quantity).sum::<Decimal>(), dec!(20));
    assert_eq!(warn.len(), 1);
    tx.commit().await.unwrap();
    f.app.assert_books_consistent().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn concurrent_issues_never_oversell(pool: PgPool) {
    let f = std::sync::Arc::new(fixture(pool).await);
    f.batch("A", "2030-01-01", dec!(5), dec!(1)).await;
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let f = f.clone();
            tokio::spawn(async move {
                let mut tx = f.tx().await;
                let r = stock::issue_fefo(
                    &mut tx,
                    &f.s,
                    f.warehouse,
                    &[(f.variant, dec!(1))],
                    "2026-06-01".parse().unwrap(),
                    false,
                    src(MovementKind::Sale),
                    &mut vec![],
                )
                .await;
                if r.is_ok() {
                    tx.commit().await.unwrap()
                }
                r.is_ok()
            })
        })
        .collect();
    let mut ok = 0;
    for t in tasks {
        ok += t.await.unwrap() as u32;
    }
    assert_eq!(ok, 5);
    f.app.assert_books_consistent().await;
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn ledger_rejects_unbalanced_and_history_is_immutable(pool: PgPool) {
    let f = fixture(pool).await;
    let mut tx = f.tx().await;
    let entry = |lines| ledger::Entry {
        date: "2026-06-01".parse().unwrap(),
        ref_type: "t",
        ref_id: Uuid::now_v7(),
        narration: "n".into(),
        lines,
    };
    let bad = entry(vec![ledger::debit(Account::Cash, dec!(1)), ledger::credit(Account::Sales, dec!(2))]);
    assert!(ledger::post(&mut tx, &f.s, bad).await.is_err());
    let party: Uuid = sqlx::query_scalar("SELECT id FROM parties").fetch_one(&mut *tx).await.unwrap();
    let good = entry(vec![
        ledger::debit(Account::Receivable, dec!(5)).party(party),
        ledger::credit(Account::Sales, dec!(5)),
    ]);
    ledger::post(&mut tx, &f.s, good).await.unwrap();
    assert_eq!(ledger::party_balance(&mut tx, party, Account::Receivable).await.unwrap(), dec!(5));
    tx.commit().await.unwrap();
    for sql in [
        "UPDATE journal_lines SET debit = 9 WHERE debit > 0",
        "DELETE FROM journal_entries",
        "DELETE FROM audit_log",
    ] {
        let mut tx = f.tx().await;
        assert!(sqlx::query(sql).execute(&mut *tx).await.is_err(), "{sql}");
    }
}

#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn numbers_are_gapless_after_rollback(pool: PgPool) {
    let f = fixture(pool).await;
    let d = "2026-06-01".parse().unwrap();
    let mut tx = f.tx().await;
    assert_eq!(numbering::next(&mut tx, f.s.org_id, "INV", d).await.unwrap(), "INV/26-27/000001");
    drop(tx);
    let mut tx = f.tx().await;
    assert_eq!(numbering::next(&mut tx, f.s.org_id, "INV", d).await.unwrap(), "INV/26-27/000001");
    assert_eq!(
        numbering::next(&mut tx, f.s.org_id, "INV", "2027-04-01".parse().unwrap()).await.unwrap(),
        "INV/27-28/000001"
    );
}
