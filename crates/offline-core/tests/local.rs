//! Encryption, identity, pricing and local records.
mod common;

use std::{sync::Arc, time::Instant};

use businessos_domain::gst::{LineInput, Supply, compute_line, document_totals};
use businessos_offline_core::{contracts::*, *};
use common::*;
use rust_decimal::{Decimal, dec};
use uuid::Uuid;

#[tokio::test]
async fn nothing_readable_is_written_to_disk() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let mut c = new_customer("Zanzibar Pharmacy");
    c.customer.billing_address = Some("Plaintext Street".into());
    app.store.create_customer(c).unwrap();
    app.sell(PARA, dec!(1));
    let mut files = 0;
    for f in std::fs::read_dir(dir.path()).unwrap() {
        let path = f.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        for word in ["Zanzibar", "Plaintext Street", "Paracetamol", "SQLite format", "CREATE TABLE", "8902"] {
            assert!(!bytes.windows(word.len()).any(|w| w == word.as_bytes()), "{word} in {path:?}");
        }
        files += 1;
    }
    assert!(files >= 3, "database, write-ahead log and till file");
}

#[tokio::test]
async fn wrong_key_leaves_the_file_intact() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let mut app = App::ready(&server, dir.path().into()).await;
    let bill = app.sell(PARA, dec!(1));
    app.store.close();
    assert_eq!(app.store.document(bill.id).unwrap_err(), Error::Closed);
    let path = app.store.path().to_owned();
    let before = std::fs::read(&path).unwrap();
    let identity = app.store.identity().clone();
    let e = Store::open(dir.path(), identity, &StoreKey::new([8; 32])).unwrap_err();
    assert_eq!(e, Error::WrongKey);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    app.reopen();
    assert_eq!(app.store.document(bill.id).unwrap().document_no.unwrap(), "P01/26-27/000042");
}

#[tokio::test]
async fn stores_belong_to_one_identity() {
    let dir = tempfile::tempdir().unwrap();
    let key = StoreKey::generate();
    let a = Identity::new("https://ERP.example.com:443/", ORG, USER).unwrap();
    assert_eq!(a, Identity::new("https://erp.example.com", ORG, USER).unwrap());
    let b = Identity::new("https://erp.example.com", ORG, Uuid::from_u128(9)).unwrap();
    assert_ne!(a.file_name(), b.file_name());
    let store = Store::open(dir.path(), a.clone(), &key).unwrap();
    store.close();
    std::fs::copy(dir.path().join(a.file_name()), dir.path().join(b.file_name())).unwrap();
    assert_eq!(Store::open(dir.path(), b, &key).unwrap_err(), Error::WrongIdentity);

    let store = Store::open(dir.path(), a, &key).unwrap();
    let mut other = me(&[]);
    other.user.id = Uuid::from_u128(9);
    assert_eq!(store.save_profile(&other).unwrap_err(), Error::WrongIdentity);
    assert!(matches!(store.quote_pos(None, None, &[]).unwrap_err(), Error::NotReady(_)));
}

#[tokio::test]
async fn searches() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let find = |q: &str| -> Vec<Uuid> {
        app.store.search_catalog(q, None, 20).unwrap().iter().map(|h| h.item.variant_id).collect()
    };
    assert_eq!(find("para 5"), [PARA]);
    assert_eq!(find("par-5"), [PARA]);
    assert_eq!(find("VIT-C-60"), [VITAMIN]);
    assert_eq!(find(""), [PARA, VITAMIN]);
    assert!(find("\" OR *").is_empty() && find("--").is_empty() && find("NEAR(").is_empty());
    let hit = app.store.find_barcode(" 8902 ", None).unwrap();
    assert_eq!((hit.len(), hit[0].item.variant_id, hit[0].available), (1, PARA, dec!(5)));
    assert!(app.store.find_barcode("890", None).unwrap().is_empty());
    let customers = |q: &str| app.store.search_customers(q, 20).unwrap().len();
    assert_eq!((customers("asha"), customers("C00002"), customers("98765"), customers("zz")), (1, 1, 3, 0));
}

fn expected(lines: &[(Decimal, Decimal, bool, Decimal)], supply: Supply) -> Decimal {
    let lines: Vec<_> = lines
        .iter()
        .map(|&(quantity, unit_price, price_includes_tax, gst_rate)| {
            let l =
                LineInput { quantity, unit_price, price_includes_tax, discount_percent: dec!(0), gst_rate };
            compute_line(&l, supply).unwrap()
        })
        .collect();
    document_totals(&lines).grand_total
}

#[tokio::test]
async fn quotes_follow_the_domain_rules() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    // Channel list for MR orders, inter-state.
    let q = app.store.quote(&order(MUMBAI, vec![item(PARA, dec!(3)), item(VITAMIN, dec!(1))])).unwrap();
    assert_eq!((q.lines[0].unit_price, q.lines[0].price_source), (dec!(90), PriceSource::ChannelList));
    assert_eq!(q.place_of_supply, "27");
    assert!(q.totals.igst_total > dec!(0) && q.totals.cgst_total.is_zero());
    let want = expected(
        &[(dec!(3), dec!(90), false, dec!(12)), (dec!(1), dec!(118), true, dec!(18))],
        Supply::InterState,
    );
    assert_eq!(q.totals.grand_total, want);
    // The customer's own list from 10 pieces, intra-state.
    let q = app.store.quote(&order(ASHA, vec![item(PARA, dec!(10))])).unwrap();
    assert_eq!((q.lines[0].unit_price, q.lines[0].price_source), (dec!(80.25), PriceSource::CustomerList));
    assert_eq!(
        q.totals.grand_total,
        expected(&[(dec!(10), dec!(80.25), false, dec!(12))], Supply::IntraState)
    );
    assert_eq!(q.credit_available, Some(dec!(1000)));

    // An order leaves the pricing to the server, a bill carries what was charged.
    let o = app.store.create_order(order(ASHA, vec![item(PARA, dec!(10))])).unwrap();
    let Draft::Order(o) = o.draft else { panic!() };
    assert_eq!((o.items[0].unit_price, o.warehouse_id), (None, Some(MAIN)));
    let Draft::PosSale(s) = app.sell(PARA, dec!(1)).draft else { panic!() };
    assert_eq!((s.items[0].unit_price, s.items[0].price_includes_tax), (Some(dec!(100.50)), Some(false)));
}

#[tokio::test]
async fn tenders_and_credit() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let sell = |c, paid| app.store.create_pos_sale(sale(c, vec![item(VITAMIN, dec!(5))], paid)); // 590
    assert!(matches!(sell(None, dec!(591)).unwrap_err(), Error::Invalid { .. }));
    assert_eq!(
        sell(None, dec!(500)).unwrap_err(),
        Error::CreditExceeded { due: dec!(90), available: dec!(0) }
    );
    assert!(sell(Some(WALKIN), dec!(500)).is_err());
    sell(Some(ASHA), dec!(0)).unwrap();
    assert_eq!(app.store.customer(ASHA).unwrap().estimated_outstanding, dec!(590));
    assert_eq!(
        sell(Some(ASHA), dec!(0)).unwrap_err(),
        Error::CreditExceeded { due: dec!(590), available: dec!(410) }
    );
    app.store.create_payment(payment(ASHA, dec!(300))).unwrap();
    sell(Some(ASHA), dec!(0)).unwrap();
    sell(Some(MUMBAI), dec!(0)).unwrap();
    // Failed attempts used no number.
    assert_eq!(app.store.next_invoice_serial().unwrap(), 45);
    assert_eq!(app.stock(VITAMIN), dec!(85));
}

#[tokio::test]
async fn permissions_and_input_are_checked() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.store.save_profile(&me(&["pos.sell".into(), "customers.write".into()])).unwrap();
    let denied = |e: Error| matches!(e, Error::PermissionDenied(_));
    assert!(denied(app.store.create_order(order(ASHA, vec![item(PARA, dec!(1))])).unwrap_err()));
    let mut cheap = item(VITAMIN, dec!(1));
    cheap.unit_price = Some(dec!(1));
    assert!(denied(app.store.create_pos_sale(sale(None, vec![cheap], dec!(1))).unwrap_err()));
    let mut discounted = item(VITAMIN, dec!(1));
    discounted.discount_percent = dec!(50);
    app.store.create_pos_sale(sale(None, vec![discounted], dec!(59))).unwrap();
    let mut c = new_customer("X");
    c.customer.credit_limit = Some(dec!(5));
    assert!(denied(app.store.create_customer(c).unwrap_err()));
    let huge = Decimal::MAX.trunc();
    for q in [dec!(0), dec!(-1), dec!(0.0001), huge] {
        assert!(app.store.quote_pos(None, None, &[item(VITAMIN, q), item(VITAMIN, q)]).is_err());
    }
    assert!(matches!(
        app.store.quote_pos(None, None, &[item(ORG, dec!(1))]).unwrap_err(),
        Error::NotFound { .. }
    ));
}

#[tokio::test]
async fn repeated_call_makes_one_bill() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let s = sale(None, vec![item(VITAMIN, dec!(1))], dec!(118));
    let a = app.store.create_pos_sale(s.clone()).unwrap();
    let b = app.store.create_pos_sale(s.clone()).unwrap();
    assert_eq!((a.document_no, a.mutation_id), (b.document_no, b.mutation_id));
    let mut other = s;
    other.items[0].quantity = dec!(2);
    assert_eq!(app.store.create_pos_sale(other).unwrap_err(), Error::DuplicateId);
}

#[tokio::test]
async fn serials_roll_over_with_the_indian_fiscal_year() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let no = || app.sell(VITAMIN, dec!(1)).document_no.unwrap();
    app.set_now("2027-03-31T18:29:59Z"); // 23:59:59 IST
    assert_eq!(no(), "P01/26-27/000042");
    app.set_now("2027-03-31T18:30:00Z"); // midnight IST
    assert_eq!(no(), "P01/27-28/000001");
    assert_eq!(no(), "P01/27-28/000002");
    app.set_now("2027-03-31T18:29:59Z");
    let late = app.sell(VITAMIN, dec!(1));
    assert_eq!(late.document_no.unwrap(), "P01/26-27/000043");
    assert_eq!(late.warnings.len(), 1, "clock went backwards");
}

#[tokio::test]
async fn serial_is_the_highest_of_server_and_device() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let mut till = app.store.device().unwrap().unwrap();
    app.sell(VITAMIN, dec!(1)); // 42
    till.last_invoice_serial = 10;
    app.store.assign_device(&till).unwrap();
    assert_eq!(app.store.next_invoice_serial().unwrap(), 43);
    till.last_invoice_serial = 99;
    app.store.assign_device(&till).unwrap();
    assert_eq!(app.store.next_invoice_serial().unwrap(), 100);
    // A serial counts for the year it was reported for.
    till.fiscal_year = "27-28".into();
    till.last_invoice_serial = 500;
    app.store.assign_device(&till).unwrap();
    assert_eq!(app.store.next_invoice_serial().unwrap(), 100);
    till.fiscal_year = "2027".into();
    assert!(app.store.assign_device(&till).is_err());
    till.is_active = false;
    assert_eq!(app.store.assign_device(&till).unwrap_err(), Error::DeviceInactive);

    // Reinstall: nothing local is left, the server knows bill 42 was used.
    app.engine.sync_now().await.unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let app = App::new(&server, elsewhere.path().into()).await;
    app.engine.sync_now().await.unwrap();
    let s = sale(None, vec![item(VITAMIN, dec!(1))], dec!(118));
    assert_eq!(app.store.create_pos_sale(s).unwrap_err(), Error::DeviceNotAssigned);
    app.store.assign_device(&app.http.devices().await.unwrap()[0]).unwrap();
    assert_eq!(app.sell(VITAMIN, dec!(1)).document_no.unwrap(), "P01/26-27/000043");
}

#[tokio::test]
async fn wipe_needs_force_and_remembers_serials() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    app.sell(VITAMIN, dec!(1)); // 42, never synced
    let till = app.store.device().unwrap().unwrap();

    // Another account on the same machine must not number bills in the same series.
    let other_user = Uuid::from_u128(9);
    let id = Identity::new(&server.url, ORG, other_user).unwrap();
    let clock = Arc::new(|| at("2026-12-28T11:00:00Z"));
    let other = Store::open_with_clock(dir.path(), id, &app.key, clock).unwrap();
    let mut profile = me(&["*".into()]);
    profile.user.id = other_user;
    other.save_profile(&profile).unwrap();
    assert_eq!(other.assign_device(&till).unwrap_err(), Error::DeviceInUse);
    assert_eq!(app.store.release_device().unwrap_err(), Error::PendingItems { count: 1 });

    assert_eq!(app.store.wipe(false).unwrap_err(), Error::PendingItems { count: 1 });
    assert!(app.store.path().exists());
    app.store.wipe(true).unwrap();
    assert!(!app.store.path().exists());
    assert_eq!(app.store.device().unwrap_err(), Error::Closed);
    other.assign_device(&till).unwrap();
    assert_eq!(other.next_invoice_serial().unwrap(), 43);
}

#[tokio::test]
async fn errors_and_documents_serialize_for_a_ui() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let e = serde_json::to_value(ErrorReport::from(Error::PendingItems { count: 2 })).unwrap();
    assert_eq!(e["code"], "PENDING_ITEMS");
    assert_eq!(e["detail"]["count"], 2);
    assert!(e["message"].as_str().unwrap().contains('2'));
    for e in [Error::WrongKey, TransportError::Unauthorized.into()] {
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Error>(&text).unwrap(), e);
    }
    let doc = serde_json::to_value(app.sell(PARA, dec!(1))).unwrap();
    assert_eq!((&doc["kind"], &doc["status"]), (&"pos_sale.create".into(), &"pending".into()));
    assert_eq!(doc["priced"]["lines"][0]["hsn_code"], "3004");
    assert!(doc["grand_total"].is_string());
}

#[tokio::test]
async fn twenty_thousand_products() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    {
        let mut s = server.lock();
        for i in 0..20_000u128 {
            let id = Uuid::from_u128(0x1_0000 + i);
            let v = product(
                id,
                &format!("Tablet {i} strip"),
                &format!("TAB-{i}"),
                &format!("99{i:08}"),
                "10",
                true,
                "5",
            );
            s.put(sync::SyncEntity::CatalogItem, id, v);
        }
    }
    let app = App::new(&server, dir.path().into()).await;
    let engine = SyncEngine::new(
        app.store.clone(),
        app.http.clone(),
        SyncConfig { page_size: 1000, ..Default::default() },
    )
    .unwrap();
    let t = Instant::now();
    engine.sync_now().await.unwrap();
    let pull = t.elapsed();
    let mut times = vec![];
    for q in ["t", "tab", "tablet 1999", "TAB-12345", "strip"] {
        let t = Instant::now();
        assert!(!app.store.search_catalog(q, None, 50).unwrap().is_empty(), "{q}");
        times.push((q, t.elapsed()));
    }
    let t = Instant::now();
    assert_eq!(app.store.find_barcode("9900012345", None).unwrap()[0].item.sku, "TAB-12345");
    times.push(("barcode", t.elapsed()));
    println!("pull {pull:?}, {times:?}");
    assert!(times.iter().all(|(_, d)| d.as_millis() < 1000), "{times:?}");
}

#[tokio::test]
async fn new_customers_are_validated_like_on_the_server() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let create = |f: fn(&mut parties::CustomerInput)| {
        let mut c = new_customer("X");
        f(&mut c.customer);
        app.store.create_customer(c)
    };
    let field = |r: Result<LocalDocument>| match r.unwrap_err() {
        Error::Invalid { field, .. } => field,
        e => panic!("{e:?}"),
    };
    assert_eq!(field(create(|c| c.state_code = "77".into())), "state_code");
    assert_eq!(field(create(|c| c.gstin = Some("24AAPFU0939F1ZW".into()))), "gstin");
    assert_eq!(field(create(|c| c.gstin = Some("27AAPFU0939F1ZV".into()))), "gstin", "other state");
    assert_eq!(field(create(|c| c.email = Some("a@b".into()))), "email");
    assert_eq!(field(create(|c| c.phone = Some("12x".into()))), "phone");
    let ok = create(|c| {
        c.state_code = "27".into();
        c.gstin = Some(" 27aapfu0939f1zv ".into());
        c.email = Some(" ".into());
    });
    let Draft::Customer(c) = ok.unwrap().draft else { panic!() };
    assert_eq!((c.customer.gstin.as_deref(), c.customer.email), (Some("27AAPFU0939F1ZV"), None));
}

#[tokio::test]
async fn an_unregistered_seller_charges_no_gst() {
    let (server, dir) = (Server::start().await, tempfile::tempdir().unwrap());
    let app = App::ready(&server, dir.path().into()).await;
    let mut me = app.store.profile().unwrap().unwrap();
    me.organization.gstin = None;
    app.store.save_profile(&me).unwrap();
    let Draft::PosSale(s) = app.sell(PARA, dec!(1)).draft else { panic!() };
    assert_eq!(s.items[0].gst_rate, Some(dec!(0)));
    let q = app.store.quote(&order(ASHA, vec![item(PARA, dec!(1)), item(VITAMIN, dec!(1))])).unwrap();
    assert_eq!((q.totals.cgst_total, q.totals.igst_total), (dec!(0), dec!(0)));
}
