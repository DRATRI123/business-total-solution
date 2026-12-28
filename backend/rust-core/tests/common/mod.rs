//! Shared harness: `#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]` gives every test
//! its own migrated database; `TestApp` drives the real router over it.
#![allow(dead_code)]
use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request, StatusCode},
};
use businessos_server::{AppState, app, auth::hash_password, config::Config, db::Db, kernel::validate};
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

pub const PASSWORD: &str = "correct horse battery";

#[derive(Clone)]
pub struct TestApp {
    pub router: Router,
    pub pool: PgPool,
    pub token: String,
    pub org: Uuid,
    pub user: Uuid,
}

pub fn router(pool: &PgPool) -> Router {
    app(AppState::new(
        Db::new(pool.clone()),
        Config {
            database_url: String::new(),
            bind: String::new(),
            jwt_secret: "test-secret-test-secret-test-secret".into(),
            allowed_origins: vec![],
            secure_cookies: true,
            allow_signup: true,
            trust_proxy: false,
            db_max_connections: 5,
        },
    ))
}

pub async fn send(router: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let res = router.clone().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| panic!("not JSON ({status}): {}", String::from_utf8_lossy(&bytes)))
    };
    (status, headers, body)
}

/// A GSTIN of `state` with a correct check digit.
pub fn gstin(state: &str) -> String {
    let stem = format!("{state}AAPFU0939F1Z");
    ('0'..='9').chain('A'..='Z').map(|c| format!("{stem}{c}")).find(|g| validate::is_gstin(g)).unwrap()
}

impl TestApp {
    /// Fresh organization in state 24, signed in as its owner.
    pub async fn new(pool: PgPool) -> Self {
        let router = router(&pool);
        Self::register(router, pool, "owner@example.com").await
    }

    pub async fn register(router: Router, pool: PgPool, email: &str) -> Self {
        let body = json!({"organization_name": "Test Pharma", "state_code": "24", "gstin": gstin("24"),
            "full_name": "Owner", "email": email, "password": PASSWORD});
        let req = Request::post("/api/v1/auth/register").header("content-type", "application/json");
        let (status, _, v) = send(&router, req.body(body.to_string().into()).unwrap()).await;
        assert_eq!(status, 201, "{v}");
        Self::from_session(router, pool, &v)
    }

    fn from_session(router: Router, pool: PgPool, v: &Value) -> Self {
        Self {
            router,
            pool,
            token: v["access_token"].as_str().unwrap().into(),
            org: v["me"]["organization"]["id"].as_str().unwrap().parse().unwrap(),
            user: v["me"]["user"]["id"].as_str().unwrap().parse().unwrap(),
        }
    }

    /// Another user of the same organization holding one of the default roles.
    pub async fn as_role(&self, role: &str) -> Self {
        let id = Uuid::now_v7();
        let email = format!("{id}@example.com");
        let hash = hash_password(PASSWORD.into()).await.unwrap();
        let mut tx = Db::new(self.pool.clone()).tenant(self.org).await.unwrap();
        let n = sqlx::query(
            "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id)
             SELECT $1, organization_id, $2, $3, $4, id FROM roles WHERE name = $3",
        )
        .bind(id)
        .bind(&email)
        .bind(role)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(n.rows_affected(), 1, "no role {role}");
        tx.commit().await.unwrap();
        let req = Request::post("/api/v1/auth/login").header("content-type", "application/json");
        let body = json!({"email": email, "password": PASSWORD}).to_string();
        let (status, _, v) = send(&self.router, req.body(body.into()).unwrap()).await;
        assert_eq!(status, 200, "{v}");
        Self::from_session(self.router.clone(), self.pool.clone(), &v)
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .header("idempotency-key", key.map_or_else(|| Uuid::now_v7().to_string(), str::to_owned));
        if body.is_none() {
            req = req.header("content-length", "0");
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let (status, _, v) = send(&self.router, req.body(body).unwrap()).await;
        (status, v)
    }

    pub async fn get(&self, path: &str) -> Value {
        let (status, v) = self.call("GET", path, None, None).await;
        assert_eq!(status, 200, "GET {path}: {v}");
        v
    }
    /// POST that must succeed.
    pub async fn post(&self, path: &str, body: Value) -> Value {
        let (status, v) = self.call("POST", path, None, Some(body)).await;
        assert!(status.is_success(), "POST {path}: {status} {v}");
        v
    }
    pub async fn put(&self, path: &str, body: Value) -> Value {
        let (status, v) = self.call("PUT", path, None, Some(body)).await;
        assert!(status.is_success(), "PUT {path}: {status} {v}");
        v
    }
    /// Request that must fail with this status and error code.
    pub async fn fails(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        status: u16,
        code: &str,
    ) -> Value {
        let (s, v) = self.call(method, path, None, body).await;
        assert_eq!(
            (s.as_u16(), v["error"]["code"].as_str().unwrap_or("")),
            (status, code),
            "{method} {path}: {v}"
        );
        v
    }

    /// Every invariant that must hold after any sequence of operations.
    pub async fn assert_books_consistent(&self) {
        let mut tx = Db::new(self.pool.clone()).tenant(self.org).await.unwrap();
        for (what, sql) in [
            ("journal balances", "SELECT count(*) FROM (SELECT 1 FROM journal_lines GROUP BY entry_id HAVING sum(debit) <> sum(credit)) x"),
            ("on_hand equals movements",
             "SELECT count(*) FROM stock_balances b WHERE b.on_hand <> (SELECT coalesce(sum(m.quantity),0) FROM stock_movements m
              WHERE m.warehouse_id=b.warehouse_id AND m.variant_id=b.variant_id AND m.batch_id IS NOT DISTINCT FROM b.batch_id)"),
            ("reserved equals active reservations",
             "SELECT count(*) FROM stock_balances b WHERE b.reserved <> (SELECT coalesce(sum(r.quantity),0) FROM stock_reservations r
              WHERE r.status='active' AND r.warehouse_id=b.warehouse_id AND r.variant_id=b.variant_id AND r.batch_id IS NOT DISTINCT FROM b.batch_id)"),
            ("invoice items add up",
             "SELECT count(*) FROM invoices i WHERE i.grand_total <> i.taxable_total+i.cgst_total+i.sgst_total+i.igst_total+i.round_off
              OR i.taxable_total <> (SELECT sum(taxable) FROM invoice_items t WHERE t.invoice_id=i.id)"),
            ("payments are not over-used",
             "SELECT count(*) FROM payments p WHERE p.amount < (SELECT coalesce(sum(a.amount),0) FROM payment_allocations a WHERE a.payment_id=p.id)
              + (SELECT coalesce(sum(u.amount),0) FROM advance_uses u WHERE u.from_payment_id=p.id)"),
            ("credit notes are not over-used",
             "SELECT count(*) FROM credit_notes n WHERE n.grand_total < n.settled_on_invoice
              + (SELECT coalesce(sum(u.amount),0) FROM advance_uses u WHERE u.from_credit_note_id=n.id)"),
            ("invoices are settled by receipts, advances and credit notes",
             "SELECT count(*) FROM invoices i WHERE i.amount_settled <> (SELECT coalesce(sum(a.amount),0) FROM payment_allocations a WHERE a.invoice_id=i.id)
              + (SELECT coalesce(sum(u.amount),0) FROM advance_uses u WHERE u.invoice_id=i.id)
              + (SELECT coalesce(sum(n.settled_on_invoice),0) FROM credit_notes n WHERE n.invoice_id=i.id)"),
            ("refunds are taken from advances",
             "SELECT count(*) FROM payments p JOIN parties c ON c.id=p.party_id WHERE p.direction='out' AND c.kind='customer'
              AND p.amount <> (SELECT coalesce(sum(u.amount),0) FROM advance_uses u WHERE u.refund_payment_id=p.id)"),
            ("advances stay with their customer",
             "SELECT count(*) FROM advance_uses u LEFT JOIN payments p ON p.id=u.from_payment_id LEFT JOIN credit_notes n ON n.id=u.from_credit_note_id
              LEFT JOIN invoices i ON i.id=u.invoice_id LEFT JOIN payments r ON r.id=u.refund_payment_id
              WHERE coalesce(p.party_id, n.customer_id) <> coalesce(i.customer_id, r.party_id)"),
        ] {
            let bad: i64 = sqlx::query_scalar(sql).fetch_one(&mut *tx).await.unwrap();
            assert_eq!(bad, 0, "{what}");
        }
    }

    /// The inventory account shows what the goods on hand cost.
    pub async fn assert_stock_value_booked(&self) {
        let mut tx = Db::new(self.pool.clone()).tenant(self.org).await.unwrap();
        // Every movement rounds the average cost to four decimals and its posting to two.
        let (account, value, tolerance): (Decimal, Decimal, Decimal) = sqlx::query_as(
            "SELECT (SELECT coalesce(sum(l.debit-l.credit),0) FROM journal_lines l JOIN accounts a ON a.id=l.account_id WHERE a.code='1200'),
                    (SELECT coalesce(sum(on_hand*avg_cost),0) FROM stock_balances),
                    (SELECT count(*) * (0.01 + 0.00005 * coalesce(sum(abs(quantity)),0)) FROM stock_movements)",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert!((account - value).abs() <= tolerance, "inventory account {account}, stock value {value}");
    }
}
