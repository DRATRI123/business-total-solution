//! Being killed at any moment.
mod common;

use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};

use businessos_offline_core::{contracts::sync::SyncEntity, *};
use common::*;
use rust_decimal::dec;

/// The sync is dropped after every possible delay, the file reopened and the sync repeated.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_interrupted_anywhere_converges() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let mut app = App::ready(&server, dir.path().into()).await;
    server.lock().delay = Duration::from_millis(3);
    let mut sold = vec![];
    for i in 0..60u64 {
        if i % 3 == 0 {
            sold.push(app.sell(VITAMIN, dec!(1)));
        }
        if i % 10 == 0 {
            app.store.request_full_resync().unwrap();
        }
        match i % 7 {
            0 => server.fault("/sync/push", Fault::DropAfter),
            3 => server.fault("/sync/pull", Fault::DropAfter),
            5 => server.fault("/sync/stock", Fault::DropAfter),
            _ => {}
        }
        let _ = tokio::time::timeout(Duration::from_millis(i % 25), app.engine.sync_now()).await;
        assert_ne!(app.engine.status().unwrap().state, SyncState::Syncing);
        app.reopen();
        assert_eq!(app.stock(VITAMIN), dec!(100) - rust_decimal::Decimal::from(sold.len()), "round {i}");
    }
    server.lock().faults.clear();
    app.engine.sync_now().await.unwrap();
    let s = server.lock();
    assert_eq!(s.applied, sold.iter().map(|d| d.id).collect::<Vec<_>>());
    assert_eq!(s.stock[&(MAIN, VITAMIN)], app.stock(VITAMIN));
    assert_eq!(app.engine.status().unwrap().pending, 0);
    app.store.catalog_item(PARA).unwrap();
}

/// Only does something when started by the test below.
#[tokio::test]
async fn child_process() {
    let Ok(dir) = std::env::var("BOS_CRASH_DIR") else { return };
    let url = std::env::var("BOS_CRASH_URL").unwrap();
    let identity = Identity::new(&url, ORG, USER).unwrap();
    let store = Store::open(&PathBuf::from(dir), identity, &StoreKey::new([7; 32])).unwrap();
    loop {
        let doc = store.create_pos_sale(sale(None, vec![item(VITAMIN, dec!(1))], dec!(118))).unwrap();
        eprintln!("BILL {}", doc.document_no.unwrap());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killed_process_loses_no_bill_and_no_number() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let mut app = App::ready(&server, dir.path().into()).await;
    // The child uses the real clock.
    *app.now.lock().unwrap() = chrono::Utc::now();
    let mut printed = vec![];
    for round in 1..=4 {
        app.store.close();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_process", "--nocapture"])
            .env("BOS_CRASH_DIR", dir.path())
            .env("BOS_CRASH_URL", &server.url)
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let bill = |l: std::io::Result<String>| l.ok()?.strip_prefix("BILL ").map(str::to_owned);
        while printed.len() < round * 15 {
            printed.push(bill(lines.next().unwrap()).unwrap());
        }
        child.kill().unwrap();
        child.wait().unwrap();
        printed.extend(lines.map_while(bill));

        // The files as the crash left them, tried with a wrong key first.
        let identity = app.store.identity().clone();
        assert_eq!(Store::open(dir.path(), identity, &StoreKey::new([8; 32])).unwrap_err(), Error::WrongKey);
        app.reopen();
        let filter = DocumentFilter { limit: Some(10_000), ..Default::default() };
        let docs = app.store.documents(&filter).unwrap();
        let mut stored: Vec<_> = docs.iter().map(|d| d.document_no.clone().unwrap()).collect();
        stored.sort();
        assert!(printed.iter().all(|p| stored.contains(p)));
        // At most the one bill committed but not yet announced when the process died, per round.
        assert!(stored.len() - printed.len() <= round, "{} vs {}", stored.len(), printed.len());
        assert_eq!(app.engine.status().unwrap().pending as usize, stored.len());
        let first: i64 = stored[0].rsplit('/').next().unwrap().parse().unwrap();
        for (i, no) in stored.iter().enumerate() {
            assert!(no.ends_with(&format!("/{:06}", first + i as i64)), "gap at {no}");
        }
        assert_eq!(app.store.next_invoice_serial().unwrap(), first + stored.len() as i64);
    }
    let r = app.engine.sync_now().await.unwrap();
    assert_eq!(r.rejected, 0);
    assert_eq!(server.lock().bills.len(), r.applied);
}

/// Several windows (separate connections) billing on one file at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_billing_stays_gapless() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let second = Arc::new(Store::open(dir.path(), app.store.identity().clone(), &app.key).unwrap());
    let threads: Vec<_> = [app.store.clone(), app.store.clone(), second.clone(), second]
        .into_iter()
        .map(|s| {
            std::thread::spawn(move || {
                for _ in 0..25 {
                    s.create_pos_sale(sale(None, vec![item(VITAMIN, dec!(1))], dec!(118))).unwrap();
                }
            })
        })
        .collect();
    server.lock().put(SyncEntity::CatalogItem, PARA, product(PARA, "Changed", "P", "1", "1", true, "5"));
    app.engine.sync_now().await.unwrap();
    for t in threads {
        t.join().unwrap();
    }
    app.engine.sync_now().await.unwrap();
    assert_eq!(server.lock().bills.len(), 100);
    assert_eq!(app.stock(VITAMIN), dec!(0));
}
