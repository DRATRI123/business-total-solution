//! Second review of the QA fixes: defects that are still open. Each test asserts the correct behaviour and
//! fails until the defect is fixed.
mod common;

use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use axum::{Router, body::Body, http::Request};
use businessos_server::{
    auth::hash_password,
    db::{Db, MIGRATOR},
};
use common::{PASSWORD, TestApp, send};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use uuid::Uuid;

async fn auth(r: &Router, path: &str, body: Value) -> (u16, Value) {
    let req = Request::post(format!("/api/v1/auth/{path}"))
        .header("content-type", "application/json")
        .header("x-client-type", "native");
    let (status, _, v) = send(r, req.body(Body::from(body.to_string())).unwrap()).await;
    (status.as_u16(), v)
}

/// The real server program, so that its memory and threads can be measured on their own.
struct Server {
    child: Child,
    port: u16,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    async fn start(pool: &PgPool, port: u16) -> Self {
        let name: String = sqlx::query_scalar("SELECT current_database()").fetch_one(pool).await.unwrap();
        let url = std::env::var("DATABASE_URL").unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_businessos-server"))
            .env("DATABASE_URL", format!("{}/{name}", url.rsplit_once('/').unwrap().0))
            .env("JWT_SECRET", "test-secret-test-secret-test-secret")
            .env("BIND_ADDR", format!("127.0.0.1:{port}"))
            .env("TRUST_PROXY", "true")
            .env("DB_MAX_CONNECTIONS", "5")
            .env("RUST_LOG", "error")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let server = Self { child, port };
        for _ in 0..200 {
            if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                return server;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the server does not start");
    }
    fn status(&self, key: &str) -> u64 {
        let text = std::fs::read_to_string(format!("/proc/{}/status", self.child.id())).unwrap();
        let line = text.lines().find(|l| l.starts_with(key)).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }
    /// Sends a login and returns the open connection.
    async fn ask(&self, ip: &str, email: &str, password: &str) -> TcpStream {
        let body = json!({"email": email, "password": password}).to_string();
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let head = format!(
            "POST /api/v1/auth/login HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nX-Forwarded-For: {ip}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        s.write_all(format!("{head}{body}").as_bytes()).await.unwrap();
        s
    }
    async fn login(&self, ip: &str, email: &str, password: &str) -> u16 {
        let mut s = self.ask(ip, email, password).await;
        let mut answer = vec![];
        s.read_to_end(&mut answer).await.unwrap();
        String::from_utf8_lossy(&answer).split(' ').nth(1).unwrap().parse().unwrap()
    }
}

/// The limiter keeps every e-mail text it was sent, up to the 2 MB body limit, and never drops it below 10,000 keys.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn refused_logins_do_not_fill_the_memory(pool: PgPool) {
    let server = Server::start(&pool, 19_411).await;
    for n in 0..8 {
        server.login("10.0.0.1", &format!("warm{n}"), "x").await;
    }
    let before = server.status("VmRSS");
    for n in 0..60 {
        let email = format!("{n}{}", "x".repeat(2_000_000));
        let status = server.login("10.0.0.2", &email, "x").await;
        assert!(status == 401 || status == 422, "{status}");
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let grown = server.status("VmRSS").saturating_sub(before) / 1024;
    println!("60 refused logins from one address keep {grown} MB");
    // Control: once the address has used its 100 attempts, the same requests are not kept.
    for n in 0..40 {
        server.login("10.0.0.2", &format!("s{n}"), "x").await;
    }
    let before = server.status("VmRSS");
    for n in 0..60 {
        assert_eq!(server.login("10.0.0.2", &format!("{n}{}", "y".repeat(2_000_000)), "x").await, 429);
    }
    println!("60 more, refused for the address: {} MB", server.status("VmRSS").saturating_sub(before) / 1024);
    assert!(grown < 60, "60 refused logins from one address keep {grown} MB");
}

/// Hanging up frees the hashing slot although the hash goes on, so the limit of four does not hold.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn hanging_up_does_not_free_a_running_hash(pool: PgPool) {
    let server = Server::start(&pool, 19_412).await;
    // Fills the four slots normally, to know the usual peak.
    let mut polite = vec![];
    for n in 0..12 {
        polite.push(server.ask("10.0.0.1", &format!("p{n}@example.com"), "x").await);
    }
    for mut p in polite {
        p.read_to_end(&mut vec![]).await.unwrap();
    }
    let usual = (server.status("Threads"), server.status("VmHWM") / 1024);
    let mut open = vec![];
    for n in 0..90 {
        open.push((Instant::now(), server.ask("10.0.0.2", &format!("a{n}@example.com"), "x").await));
        tokio::time::sleep(Duration::from_millis(2)).await;
        open.retain(|(since, _)| since.elapsed() < Duration::from_millis(12));
    }
    drop(open);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let rude = (server.status("Threads"), server.status("VmHWM") / 1024);
    println!("threads and peak MB: usual {usual:?}, with callers that hang up {rude:?}");
    // Four hashes need 76 MB.
    assert!(rude.1 < usual.1 + 60, "usual {usual:?}, with callers that hang up {rude:?}");
}

/// Attempts that failed because of the server must not lock the user out.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn a_database_failure_does_not_lock_users_out(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let creds = json!({"email": "owner@example.com", "password": PASSWORD});
    sqlx::query("ALTER TABLE users RENAME TO users_away").execute(&a.pool).await.unwrap();
    for _ in 0..10 {
        assert_eq!(auth(&a.router, "login", creds.clone()).await.0, 500);
    }
    sqlx::query("ALTER TABLE users_away RENAME TO users").execute(&a.pool).await.unwrap();
    assert_eq!(auth(&a.router, "login", creds).await.0, 200, "locked out for 15 minutes");
}

/// A token refresh takes the session lock and then needs the user row; a password reset or deactivation holds the
/// user row and then wants the session lock. PostgreSQL ends the deadlock after a second by failing one of them.
#[sqlx::test(migrator = "businessos_server::db::MIGRATOR")]
async fn refreshing_and_resetting_do_not_deadlock(pool: PgPool) {
    let a = TestApp::new(pool).await;
    let hash = hash_password(PASSWORD.into()).await.unwrap();
    let (mut admin, mut user, mut alive) = (0, 0, 0);
    for round in 0..60u64 {
        let id = Uuid::now_v7();
        let email = format!("{id}@example.com");
        let mut tx = Db::new(a.pool.clone()).tenant(a.org).await.unwrap();
        let role: Uuid = sqlx::query_scalar(
            "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id)
             SELECT $1, organization_id, $2, 'Cashier', $3, id FROM roles WHERE name = 'Cashier' RETURNING role_id",
        )
        .bind(id)
        .bind(&email)
        .bind(&hash)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let (_, v) = auth(&a.router, "login", json!({"email": email, "password": PASSWORD})).await;
        let token = json!({"refresh_token": v["refresh_token"]});
        let refreshes: Vec<_> = (0..3)
            .map(|n| {
                let (r, t) = (a.router.clone(), token.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(round % 6 + n)).await;
                    auth(&r, "refresh", t).await
                })
            })
            .collect();
        let body = json!({"full_name": "Cashier", "role_id": role, "is_active": false});
        let (status, _) = a.call("PUT", &format!("/users/{id}"), None, Some(body)).await;
        admin += (status == 409) as u32;
        for r in refreshes {
            let (code, v) = r.await.unwrap();
            user += (code == 409) as u32;
            if code == 200 && status == 200 {
                let (code, _) =
                    auth(&a.router, "refresh", json!({"refresh_token": v["refresh_token"]})).await;
                alive += (code == 200) as u32;
            }
        }
    }
    println!(
        "60 rounds: {admin} deactivations and {user} refreshes failed with RETRY, {alive} sessions survived"
    );
    assert_eq!(alive, 0, "sessions survived");
    assert_eq!((admin, user), (0, 0), "(deactivations, refreshes) failed with RETRY");
}

/// Default roles are copied when an organization is created and cannot be edited, so upgrades must extend them.
#[sqlx::test(migrations = false)]
async fn accountants_of_existing_organizations_can_close_the_books(pool: PgPool) {
    MIGRATOR.run_to(6, &pool).await.unwrap();
    let org = Uuid::now_v7();
    // The role as release 0006 wrote it.
    let mut tx = Db::new(pool.clone()).tenant(org).await.unwrap();
    sqlx::query("INSERT INTO organizations (id, name, state_code) VALUES ($1, 'Old customer', '24')")
        .bind(org)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO roles (id, organization_id, name, is_system, permissions)
         VALUES ($1, $2, 'Accountant', true, '{payments.read,accounting.read,reports.read}')",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    let mut tx = Db::new(pool.clone()).tenant(org).await.unwrap();
    let held: Vec<String> = sqlx::query_scalar("SELECT permissions FROM roles WHERE name = 'Accountant'")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(held.iter().any(|p| p == "accounting.close"), "{held:?}");
}

/// Before 0007 the same supplier bill could be booked as "INV-1" and "inv-1" (QA-06). Such a database must still
/// upgrade; receipts are append-only, so nobody can remove the second one first.
#[sqlx::test(migrations = false)]
async fn databases_with_a_bill_booked_twice_can_upgrade(pool: PgPool) {
    MIGRATOR.run_to(6, &pool).await.unwrap();
    let org = Uuid::now_v7();
    let mut tx = Db::new(pool.clone()).tenant(org).await.unwrap();
    for sql in [
        "INSERT INTO organizations (id, name, state_code) VALUES ($1, 'Old customer', '24')",
        "INSERT INTO warehouses (id, organization_id, code, name, state_code, is_default) VALUES ($1, $1, 'MAIN', 'Main', '24', true)",
        "INSERT INTO parties (id, organization_id, kind, code, name, state_code) VALUES ($1, $1, 'supplier', 'S', 'S', '24')",
        "INSERT INTO goods_receipts (id, organization_id, receipt_no, supplier_id, warehouse_id, supplier_invoice_no, supplier_invoice_date,
           taxable_total, cgst_total, sgst_total, igst_total, grand_total, created_by)
         SELECT gen_random_uuid(), $1, 'G-' || no, $1, $1, no, '2026-05-01', 1, 0, 0, 0, 1, $1 FROM unnest('{INV-1,inv-1}'::text[]) no",
    ] {
        sqlx::query(sql).bind(org).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    MIGRATOR.run(&pool).await.expect("the upgrade stops");
}
