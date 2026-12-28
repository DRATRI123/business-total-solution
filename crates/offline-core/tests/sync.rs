//! The sync engine against a contract-abiding server that fails on demand.
mod common;

use std::{sync::Arc, time::Duration};

use businessos_offline_core::{contracts::sync::SyncEntity, *};
use common::*;
use rust_decimal::dec;
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

fn is_offline(e: &Error) -> bool {
    matches!(e, Error::Sync(TransportError::Offline { .. }))
}

#[tokio::test]
async fn all_kinds_reach_the_server_in_order() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let c = app.store.create_customer(new_customer("Dr Rao")).unwrap();
    let o = app.store.create_order(order(c.id, vec![item(PARA, dec!(2))])).unwrap();
    let mut v = visit(c.id);
    v.order_id = Some(o.id);
    let v = app.store.create_visit(v).unwrap();
    let p = app.store.create_payment(payment(ASHA, dec!(100))).unwrap();
    let b = app.sell(PARA, dec!(1));
    assert_eq!(app.engine.status().unwrap().pending, 5);
    assert!(app.store.customer(c.id).unwrap().is_local);

    let r = app.engine.sync_now().await.unwrap();
    assert_eq!((r.applied, r.rejected), (5, 0));
    assert_eq!(server.lock().applied, [c.id, o.id, v.id, p.id, b.id]);
    let status = app.engine.status().unwrap();
    assert_eq!((status.state, status.pending, status.last_error), (SyncState::Idle, 0, None));
    assert!(status.last_success.is_some());
    assert_eq!(app.store.document(o.id).unwrap().document_no.unwrap(), "SO/26-27/000002");
    assert_eq!(app.store.document(b.id).unwrap().status, DocumentStatus::Applied);
    let c = app.store.customer(c.id).unwrap();
    assert!(!c.is_local);
    assert_eq!(c.customer.code, "C00099");
    assert_eq!(app.engine.sync_now().await.unwrap(), SyncReport::default());
}

#[tokio::test]
async fn batches_hold_at_most_100() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let ids: Vec<_> = (0..250).map(|_| app.store.create_visit(visit(ASHA)).unwrap().id).collect();
    app.engine.sync_now().await.unwrap();
    let s = server.lock();
    assert_eq!(s.pushes.iter().map(Vec::len).collect::<Vec<_>>(), [100, 100, 50]);
    assert_eq!(s.applied, ids);
}

#[tokio::test]
async fn lost_push_response_is_repeated_not_duplicated() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let mut app = App::ready(&server, dir.path().into()).await;
    let bill = app.sell(PARA, dec!(2));
    server.fault("/sync/push", Fault::DropAfter);
    let e = app.engine.sync_now().await.unwrap_err();
    assert!(is_offline(&e), "{e:?}");
    assert_eq!(server.lock().applied, [bill.id]);
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Pending);
    assert_eq!(app.stock(PARA), dec!(3), "stock not pulled, so not counted twice");
    assert_eq!(app.engine.status().unwrap().state, SyncState::Offline);

    app.reopen();
    assert_eq!(app.engine.status().unwrap().state, SyncState::Offline, "survives a restart");
    app.engine.sync_now().await.unwrap();
    let s = server.lock();
    assert_eq!((s.applied.len(), s.pushes[0] == s.pushes[1]), (1, true));
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Applied);
    assert_eq!(app.stock(PARA), dec!(3));
}

#[tokio::test]
async fn partial_results_leave_the_rest_pending() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let ids: Vec<_> = (0..5).map(|_| app.store.create_visit(visit(ASHA)).unwrap().id).collect();
    server.lock().partial = Some(2);
    server.fault("/sync/pull", Fault::DropBefore);
    app.engine.sync_now().await.unwrap_err();
    {
        let s = server.lock();
        assert_eq!(s.pushes.iter().map(Vec::len).collect::<Vec<_>>(), [5, 3]);
        assert_eq!(s.applied, ids);
    }
    app.store.create_visit(visit(ASHA)).unwrap();
    server.lock().partial = Some(0);
    let e = app.engine.sync_now().await.unwrap_err();
    assert!(matches!(e, Error::Sync(TransportError::Server { .. })));
    let s = app.engine.status().unwrap();
    assert_eq!((s.state, s.pending), (SyncState::ServerError, 1));
}

#[tokio::test]
async fn server_error_on_push_still_delivers_master_data() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.sell(PARA, dec!(1));
    server.fault("/sync/push", Fault::Status(500));
    server.lock().put(SyncEntity::CatalogItem, PARA, product(PARA, "Renamed", "R", "1", "5", true, "5"));
    let e = app.engine.sync_now().await.unwrap_err();
    assert!(matches!(e, Error::Sync(TransportError::Server { status: 500, .. })));
    assert_eq!(app.store.catalog_item(PARA).unwrap().name, "Renamed");
    let s = app.engine.status().unwrap();
    assert_eq!((s.state, s.pending), (SyncState::ServerError, 1));
}

#[tokio::test]
async fn expired_session_is_renewed_once() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let bill = app.sell(PARA, dec!(1));
    server.lock().access.clear();
    server.lock().permissions = vec!["products.read".into()];
    app.engine.sync_now().await.unwrap();
    assert_eq!(server.lock().refreshes, 1);
    assert_eq!(app.tokens.load().unwrap().unwrap().refresh_token, "refresh-2", "rotated token saved");
    assert_eq!(app.store.profile().unwrap().unwrap().permissions, ["products.read"]);
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Applied);

    // Online calls and the engine expire together but renew only once.
    server.lock().access.clear();
    let (a, b, c) = tokio::join!(app.http.list_devices(), app.http.list_devices(), app.engine.sync_now());
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(server.lock().refreshes, 2);

    // Revoked for good: work goes on locally.
    server.lock().access.clear();
    server.lock().refresh = None;
    assert_eq!(app.engine.sync_now().await.unwrap_err(), TransportError::Unauthorized.into());
    assert_eq!(app.engine.status().unwrap().state, SyncState::Unauthorized);
    app.store.save_profile(&me(&["*".into()])).unwrap();
    let bill = app.sell(PARA, dec!(1));
    app.http.logout().await.unwrap();
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Pending);
    assert_eq!(app.engine.sync_now().await.unwrap_err(), TransportError::Unauthorized.into());
}

#[tokio::test]
async fn another_users_session_cannot_push() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.sell(PARA, dec!(1));
    let tokens = Arc::new(MemoryTokenStore::default());
    let mut t = app.tokens.load().unwrap().unwrap();
    t.user_id = Uuid::from_u128(9);
    tokens.save(&t).unwrap();
    let http = HttpTransport::new(&server.url, tokens, HttpOptions::default()).unwrap();
    let engine = SyncEngine::new(app.store.clone(), Arc::new(http), config()).unwrap();
    assert_eq!(engine.sync_now().await.unwrap_err(), Error::WrongIdentity);
    assert!(server.lock().pushes.is_empty());
}

#[tokio::test]
async fn rejected_customer_holds_back_its_records() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let c = app.store.create_customer(new_customer("Dr Rao")).unwrap();
    server.lock().reject.insert(c.id);
    app.engine.sync_now().await.unwrap();
    let doc = app.store.document(c.id).unwrap();
    assert_eq!(
        (doc.status, doc.error_code.as_deref()),
        (DocumentStatus::Rejected, Some("VALIDATION_FAILED"))
    );

    let bill = app.store.create_pos_sale(sale(Some(c.id), vec![item(VITAMIN, dec!(1))], dec!(118))).unwrap();
    let other = app.store.create_visit(visit(ASHA)).unwrap();
    assert_eq!(bill.affected_by, [c.id]);
    app.engine.sync_now().await.unwrap();
    let s = app.engine.status().unwrap();
    assert_eq!((s.pending, s.rejected, s.affected), (1, 1, 1));
    assert_eq!(app.store.document(other.id).unwrap().status, DocumentStatus::Applied);
    assert!(matches!(app.store.retry(bill.id, None).unwrap_err(), Error::InvalidState(_)));
    assert!(matches!(app.store.discard(bill.id, "x").unwrap_err(), Error::InvalidState(_)));

    // Corrected and sent again: same record, new mutation, dependents follow.
    server.lock().reject.clear();
    let Draft::Customer(mut n) = doc.draft else { panic!() };
    n.customer.name = "Dr Rao Clinic".into();
    let again = app.store.retry(c.id, Some(Draft::Customer(n))).unwrap();
    assert_ne!(again.mutation_id, doc.mutation_id);
    assert_eq!(app.store.customer(c.id).unwrap().customer.name, "Dr Rao Clinic");
    app.engine.sync_now().await.unwrap();
    let s = app.engine.status().unwrap();
    assert_eq!((s.pending, s.rejected, s.affected), (0, 0, 0));
    assert_eq!(server.lock().applied, [other.id, c.id, bill.id]);
}

#[tokio::test]
async fn rejected_bill_keeps_its_number_or_is_discarded() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let bill = app.sell(PARA, dec!(2));
    server.lock().reject.insert(bill.id);
    app.engine.sync_now().await.unwrap();
    assert_eq!(app.stock(PARA), dec!(3), "the goods are gone even if the server refused the bill");
    // The bill keeps the tax it was printed with.
    server.lock().put(
        SyncEntity::CatalogItem,
        PARA,
        product(PARA, "Paracetamol", "P", "8902", "100.50", false, "28"),
    );
    app.engine.sync_now().await.unwrap();

    let Draft::PosSale(mut s) = bill.draft.clone() else { panic!() };
    s.offline = None;
    s.items[0].quantity = dec!(3);
    s.tenders = vec![];
    assert!(app.store.retry(bill.id, Some(Draft::PosSale(s.clone()))).is_err(), "total is printed");
    s.items[0].quantity = dec!(2);
    s.tenders = vec![cash(bill.grand_total.unwrap())];
    s.tenders[0].reference = Some("drawer 2".into());
    let again = app.store.retry(bill.id, Some(Draft::PosSale(s))).unwrap();
    assert_eq!((&again.document_no, again.grand_total), (&bill.document_no, bill.grand_total));
    app.engine.sync_now().await.unwrap();
    assert_eq!(server.lock().pushes.len(), 2);

    assert!(app.store.discard(bill.id, " ").is_err());
    let gone = app.store.discard(bill.id, "entered twice").unwrap();
    assert_eq!(gone.status, DocumentStatus::Discarded);
    assert_eq!(app.stock(PARA), dec!(5));
    assert_eq!(app.sell(PARA, dec!(1)).document_no.unwrap(), "P01/26-27/000043");
    let all = app.store.documents(&DocumentFilter::default()).unwrap();
    assert_eq!(all.len(), 2, "still in the history");
}

#[tokio::test]
async fn pending_sales_stay_subtracted_from_pulled_stock() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.sell(PARA, dec!(1));
    app.engine.sync_now().await.unwrap();
    assert_eq!(app.stock(PARA), dec!(4));
    // Sold while the stock request is on its way.
    server.lock().delay = Duration::from_millis(80);
    let engine = app.engine.clone();
    let sync = tokio::spawn(async move { engine.sync_now().await });
    tokio::time::sleep(Duration::from_millis(120)).await;
    server.lock().stock.insert((MAIN, PARA), dec!(50));
    app.sell(PARA, dec!(2));
    sync.await.unwrap().unwrap();
    assert_eq!(app.stock(PARA), dec!(48));
    app.engine.sync_now().await.unwrap();
    assert_eq!((app.stock(PARA), server.lock().stock[&(MAIN, PARA)]), (dec!(48), dec!(48)));
    let short = app.sell(PARA, dec!(49));
    assert_eq!((short.warnings.len(), app.stock(PARA)), (1, dec!(-1)));
}

#[tokio::test]
async fn deletions_and_malformed_data() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    server.lock().delete(SyncEntity::CatalogItem, PARA);
    app.engine.sync_now().await.unwrap();
    assert!(app.store.search_catalog("para", None, 5).unwrap().is_empty());

    server.fault("/sync/pull", Fault::Garbage);
    let e = app.engine.sync_now().await.unwrap_err();
    assert!(matches!(e, Error::Sync(TransportError::Protocol { .. })));
    // A page with one bad record is refused as a whole and asked for again.
    server.lock().put(SyncEntity::Customer, MUMBAI, customer(MUMBAI, "C2", "New name", "27", None, None));
    server.lock().put(SyncEntity::Customer, ASHA, serde_json::json!({"id": ASHA, "name": 5}));
    assert!(matches!(app.engine.sync_now().await.unwrap_err(), Error::Sync(TransportError::Protocol { .. })));
    assert_eq!(app.store.customer(MUMBAI).unwrap().customer.name, "Mumbai Traders");
    let mut absurd = customer(ASHA, "C1", "Asha", "24", None, None);
    absurd["outstanding"] = "79228162514264337593543950335".into();
    server.lock().put(SyncEntity::Customer, ASHA, absurd);
    assert!(app.engine.sync_now().await.is_err());
    server.lock().put(SyncEntity::Customer, ASHA, customer(ASHA, "C1", "Asha", "24", None, None));
    app.engine.sync_now().await.unwrap();
    assert_eq!(app.store.customer(MUMBAI).unwrap().customer.name, "New name");
}

#[tokio::test]
async fn deactivated_till_stops_billing() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    server.lock().devices[0].last_invoice_serial = 77;
    app.engine.sync_now().await.unwrap();
    assert_eq!(app.store.next_invoice_serial().unwrap(), 78);
    server.lock().devices[0].is_active = false;
    app.engine.sync_now().await.unwrap();
    let s = sale(None, vec![item(VITAMIN, dec!(1))], dec!(118));
    assert_eq!(app.store.create_pos_sale(s).unwrap_err(), Error::DeviceInactive);
}

#[tokio::test]
async fn restored_server_triggers_one_full_resync() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let mut app = App::ready(&server, dir.path().into()).await;
    let known = app.store.create_customer(new_customer("Accepted then lost")).unwrap();
    server.lock().delay = Duration::ZERO;
    app.engine.sync_now().await.unwrap();
    let refused = app.store.create_customer(new_customer("Refused")).unwrap();
    server.lock().reject.insert(refused.id);
    app.engine.sync_now().await.unwrap();

    server.lock().restore(&[(SyncEntity::CatalogItem, PARA), (SyncEntity::Customer, known.id)]);
    let waiting = app.store.create_customer(new_customer("Waiting")).unwrap();
    let bill =
        app.store.create_pos_sale(sale(Some(waiting.id), vec![item(PARA, dec!(1))], dec!(113))).unwrap();
    server.lock().pulls.clear();

    // The push is lost and the resync breaks after the reset and its first page.
    server.fault("/sync/push", Fault::Status(503));
    let state = server.state.clone();
    let cut = tokio::spawn(async move {
        while state.lock().unwrap().pulls.len() < 3 {
            tokio::task::yield_now().await;
        }
        state.lock().unwrap().faults.push_back(("/sync/pull", Fault::DropAfter));
    });
    server.lock().delay = Duration::from_millis(30);
    assert!(is_offline(&app.engine.sync_now().await.unwrap_err()));
    cut.await.unwrap();
    {
        let s = server.lock();
        assert!(s.pulls[0].is_some() && s.pulls[1].is_none(), "{:?}", s.pulls);
        assert_eq!(s.pulls.iter().filter(|c| c.is_none()).count(), 1);
    }
    app.reopen();
    // Halfway: everything old is still there and usable.
    app.store.catalog_item(PARA).unwrap();
    for id in [known.id, refused.id, waiting.id] {
        app.store.customer(id).unwrap();
    }
    assert_eq!(app.engine.status().unwrap().pending, 2);

    // The next run pushes, then continues the resync where it stopped.
    server.lock().delay = Duration::ZERO;
    server.lock().put(
        SyncEntity::CatalogItem,
        PARA,
        product(PARA, "Paracetamol 500 mg", "P", "8902", "100.50", false, "12"),
    );
    server.lock().delete(SyncEntity::CatalogItem, VITAMIN);
    let before = server.lock().pulls.len();
    let r = app.engine.sync_now().await.unwrap();
    assert_eq!((r.applied, r.reset), (2, false));
    assert!(server.lock().pulls[before].is_some(), "resumes from its cursor");
    assert!(app.store.catalog_item(VITAMIN).is_err());
    assert!(app.store.customer(known.id).is_err(), "gone from the server, gone here");
    assert!(app.store.customer(refused.id).unwrap().is_local);
    assert!(!app.store.customer(waiting.id).unwrap().is_local);
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Applied);
    assert_eq!(app.store.documents(&DocumentFilter::default()).unwrap().len(), 4);
}

#[tokio::test]
async fn full_resync_removes_only_what_the_server_lacks() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    server.lock().restore(&[(SyncEntity::CatalogItem, PARA), (SyncEntity::PriceList, MR_LIST)]);
    let waiting = app.store.create_customer(new_customer("Waiting")).unwrap();
    server.fault("/sync/push", Fault::Status(500));
    server.lock().pulls.clear();
    app.engine.sync_now().await.unwrap_err();
    assert!(app.store.catalog_item(PARA).is_err() && app.store.catalog_item(VITAMIN).is_ok());
    assert_eq!(app.store.price_lists().unwrap().len(), 1);
    assert!(app.store.customer(waiting.id).unwrap().is_local, "not accepted yet, so kept");

    // Only one reset per run, however often the server asks.
    server.lock().restore(&[]);
    let state = server.state.clone();
    let confuse = tokio::spawn(async move {
        loop {
            state.lock().unwrap().epoch += 1;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    server.lock().delay = Duration::from_millis(20);
    let e = tokio::time::timeout(Duration::from_secs(10), app.engine.sync_now()).await.unwrap().unwrap_err();
    confuse.abort();
    let Error::Sync(TransportError::Rejected { error_code, .. }) = e else { panic!("{e:?}") };
    assert_eq!(error_code, "SYNC_RESET");
    app.store.request_full_resync().unwrap();
    server.lock().delay = Duration::ZERO;
    app.engine.sync_now().await.unwrap();
    app.store.catalog_item(VITAMIN).unwrap();
}

#[tokio::test]
async fn concurrent_calls_share_one_run() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    server.lock().delay = Duration::from_millis(20);
    server.lock().max_active = 0;
    let pulls = server.lock().pulls.len();
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let e = app.engine.clone();
            tokio::spawn(async move { e.sync_now().await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let v = app.store.create_visit(visit(ASHA)).unwrap();
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    assert_eq!(server.lock().max_active, 1);
    assert_eq!(server.lock().pulls.len() - pulls, 2);
    assert_eq!(server.lock().applied, [v.id]);
}

#[tokio::test]
async fn scheduler_backs_off_wakes_and_stops() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    for _ in 0..3 {
        server.fault("/sync/pull", Fault::DropBefore);
    }
    let (stop, stopped) = oneshot::channel::<()>();
    let wake = Arc::new(Notify::new());
    let mut status = app.engine.subscribe();
    let (engine, w) = (app.engine.clone(), wake.clone());
    let running = tokio::spawn(async move {
        engine.run(async { drop(stopped.await) }, w).await;
    });
    let wait = Duration::from_secs(10);
    let mut until = async |f: fn(&SyncStatus) -> bool| {
        tokio::time::timeout(wait, status.wait_for(f)).await.expect("in time").unwrap().clone()
    };
    until(|s| s.state == SyncState::Offline && s.next_attempt.is_some()).await;
    until(|s| s.state == SyncState::Idle && s.next_attempt.is_some()).await;
    assert!(server.lock().faults.is_empty(), "retried by itself");

    // A new record is sent without waiting for the interval of an hour.
    let v = app.store.create_visit(visit(ASHA)).unwrap();
    while !server.lock().applied.contains(&v.id) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    until(|s| s.state == SyncState::Idle && s.next_attempt.is_some() && s.pending == 0).await;

    // Signed out: no polling until woken.
    let session = server.lock().refresh.take();
    server.lock().access.clear();
    wake.notify_one();
    until(|s| s.state == SyncState::Unauthorized && s.next_attempt.is_none()).await;
    let refreshes = server.lock().refreshes;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.lock().refreshes, refreshes);
    server.lock().refresh = session;
    wake.notify_one();
    until(|s| s.state == SyncState::Idle).await;

    stop.send(()).unwrap();
    tokio::time::timeout(wait, running).await.unwrap().unwrap();
}

#[tokio::test]
async fn history_is_pruned_but_open_records_are_not() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.sell(VITAMIN, dec!(1));
    app.engine.sync_now().await.unwrap();
    app.set_now("2026-12-29T10:00:00Z");
    app.sell(VITAMIN, dec!(1));
    assert_eq!(app.store.prune_history(at("2026-12-28T00:00:00Z")).unwrap(), 0);
    assert_eq!(app.store.prune_history(at("2026-12-30T00:00:00Z")).unwrap(), 1);
    assert_eq!(app.store.documents(&DocumentFilter::default()).unwrap().len(), 1);
    assert_eq!(app.store.next_invoice_serial().unwrap(), 44);
}

#[tokio::test]
async fn plain_http_is_refused_except_on_loopback() {
    let new = |url: &str| {
        HttpTransport::new(url, Arc::new(MemoryTokenStore::default()), HttpOptions::default()).is_ok()
    };
    assert!(new("https://erp.example.com") && new("http://localhost:8080") && new("http://[::1]:1"));
    assert!(
        !new("http://erp.example.com") && !new("http://192.168.1.5") && !new("ftp://x") && !new("nonsense")
    );
}

#[tokio::test]
async fn balances_count_every_record_once() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let owes = || app.store.customer(ASHA).unwrap().estimated_outstanding;
    let credit = || {
        let q = app.store.quote(&order(ASHA, vec![item(VITAMIN, dec!(1))])).unwrap();
        q.credit_available.unwrap()
    };
    let on_credit = |n| app.store.create_pos_sale(sale(Some(ASHA), vec![item(VITAMIN, n)], dec!(0)));

    on_credit(dec!(3)).unwrap(); // 354
    app.store.create_payment(payment(ASHA, dec!(54))).unwrap();
    app.store.create_order(order(ASHA, vec![item(VITAMIN, dec!(5))])).unwrap(); // 590
    assert_eq!((owes(), app.store.customer(ASHA).unwrap().pending_orders), (dec!(300), dec!(590)));
    assert_eq!(credit(), dec!(110));
    assert!(matches!(on_credit(dec!(1)).unwrap_err(), Error::CreditExceeded { .. }));

    app.engine.sync_now().await.unwrap();
    assert_eq!((owes(), credit()), (dec!(300), dec!(700)));
    server.lock().post(ASHA, dec!(100));
    app.engine.sync_now().await.unwrap();
    assert_eq!(owes(), dec!(400));

    // Accepted, but the gateway answers 504 and the pull that follows already has the new balance.
    let bill = on_credit(dec!(1)).unwrap(); // 118
    let receipt = app.store.create_payment(payment(ASHA, dec!(18))).unwrap();
    server.fault("/sync/push", Fault::StatusAfter(504));
    app.engine.sync_now().await.unwrap_err();
    assert_eq!(app.store.document(receipt.id).unwrap().status, DocumentStatus::Pending);
    assert_eq!(owes(), dec!(618), "undecided: the cautious figure");
    app.engine.sync_now().await.unwrap();
    assert_eq!(app.store.document(bill.id).unwrap().status, DocumentStatus::Applied);
    assert_eq!(owes(), dec!(500), "nothing was re-sent, yet nothing counts twice");

    // A refused receipt gives no credit, a refused bill is still owed.
    let bill = on_credit(dec!(1)).unwrap();
    let receipt = app.store.create_payment(payment(ASHA, dec!(18))).unwrap();
    server.lock().reject.extend([bill.id, receipt.id]);
    app.engine.sync_now().await.unwrap();
    assert_eq!(owes(), dec!(618));
}

#[tokio::test]
async fn differing_server_total_is_flagged() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let o = app.store.create_order(order(ASHA, vec![item(VITAMIN, dec!(1))])).unwrap(); // 118
    server.lock().order_total = Some(dec!(125));
    app.engine.sync_now().await.unwrap();
    let same = app.store.create_order(order(ASHA, vec![item(VITAMIN, dec!(1))])).unwrap();
    server.lock().order_total = Some(dec!(118.0));
    let bill = app.sell(VITAMIN, dec!(1));
    app.engine.sync_now().await.unwrap();
    let get = |id| app.store.document(id).unwrap();
    assert_eq!((get(o.id).grand_total, get(o.id).server_total), (Some(dec!(118)), Some(dec!(125))));
    assert!(!get(same.id).total_differs && !get(bill.id).total_differs);
    assert_eq!(get(bill.id).server_total, bill.grand_total);
    let filter = DocumentFilter { total_differs: true, ..Default::default() };
    let flagged = app.store.documents(&filter).unwrap();
    assert_eq!(flagged.iter().map(|d| d.id).collect::<Vec<_>>(), [o.id]);
}

#[tokio::test]
async fn lost_refresh_answer_is_asked_for_again() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    server.lock().access.clear();
    for _ in 0..2 {
        server.fault("/auth/refresh", Fault::DropAfter);
    }
    app.engine.sync_now().await.unwrap();
    let saved = app.tokens.load().unwrap().unwrap().refresh_token;
    let s = server.lock();
    assert_eq!((s.refreshes, s.refresh.as_deref()), (3, Some(saved.as_str())));
}
