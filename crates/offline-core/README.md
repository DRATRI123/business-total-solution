# businessos-offline-core

Encrypted local database, offline billing and sync for the MR app and the POS. No UI. Used by the Tauri app on
Windows, Linux and Android. All types can be passed to a UI as JSON; request and response types are those of
`businessos-contracts` (re-exported as `contracts`).

```rust,no_run
use std::{path::Path, sync::Arc};
use businessos_offline_core::*;

# async fn demo(tokens: Arc<dyn TokenStore>, key: StoreKey) -> Result<()> {
let http = Arc::new(HttpTransport::new("https://erp.example.com", tokens, HttpOptions::default())?);
let me = http.login("asha@example.com", "password").await?; // first start only
let identity = http.identity()?.expect("signed in");
let store = Arc::new(Store::open(Path::new("/app/data"), identity, &key)?);
store.save_profile(&me)?;

let engine = Arc::new(SyncEngine::new(store.clone(), http.clone(), SyncConfig::default())?);
engine.sync_now().await?;
let till = http.list_devices().await?.remove(0); // or register_device(..)
store.assign_device(&till)?; // POS only

let wake = Arc::new(tokio::sync::Notify::new()); // connection back, app resumed, signed in, "sync now"
let shutdown = std::future::pending(); // completes when the app closes
engine.run(shutdown, wake).await;
# Ok(()) }
```

## API

| | |
|---|---|
| `Store` | `open`, `save_profile`, `profile`, `close`, `wipe(force)` |
| Master data | `search_catalog`, `find_barcode`, `catalog_item`, `search_customers`, `customer`, `warehouses`, `price_lists`, `available_stock` |
| Records | `quote`, `quote_pos`, `create_order`, `create_pos_sale`, `create_payment`, `create_visit`, `create_customer`, `document`, `documents(filter)` |
| Refused records | `retry(id, edited)`, `discard(id, reason)`; `LocalDocument::affected_by` lists refused records it depends on |
| Till | `assign_device`, `release_device`, `device`, `next_invoice_serial` |
| Upkeep | `prune_history(before)`, `request_full_resync` |
| `SyncEngine` | `sync_now`, `run(shutdown, wake)`, `status`, `subscribe` |
| `HttpTransport` | `login`, `logout`, `register_device`, `list_devices`, `call` for any other online request |

`Store` methods block for a short time; call them from `spawn_blocking` or a synchronous Tauri command.
Return errors to the UI as `ErrorReport` (`{code, detail, message}`).

## Guarantees

- **At rest:** the database and its write-ahead log are encrypted (SQLCipher). A wrong key gives `WRONG_KEY` and
  changes nothing.
- **Separation:** one file per server, organization and user. A store opens and syncs only for its own identity.
- **Nothing gets lost:** a record and its outbox entry are saved in one transaction, flushed to disk. An entry is
  settled only by a verdict of the server; after a lost answer it is sent again and the server recognizes it.
  Neither sync, logout nor a full resync deletes an undecided record; `wipe` refuses unless forced.
- **Bill numbers:** gapless per till and fiscal year (organization timezone), taken in the same transaction as the
  bill. They continue from the highest serial known to the server, this store, or a store wiped on this machine.
- **Same arithmetic:** prices, tax and totals come from `businessos-domain`. Amounts are decimal text, never floats.
- **Pull:** each page is applied with its cursor or not at all. On `SYNC_RESET` a full resync starts in the same run,
  at most once per run. It can be interrupted; records missing on the server are removed only when it completes.

## Limits

- **One till per account and machine.** Two installations billing as the same till would print the same numbers.
  Accounts sharing a data directory are stopped (`DEVICE_IN_USE`); other machines cannot be detected.
  Do not delete `till-*.json`.
- If an installation is lost with unsynced bills, register a new till instead of reusing the old one: nobody knows
  the last printed number.
- Stock, balances and available credit are estimates: the server's last figures plus undecided local records. While a
  record's fate is unknown, balances take the cautious figure. Pending orders reduce the available credit.
- After a server restore, records the server had accepted after the backup are not sent again. They remain in
  `documents()` until pruned.
- Offline payments are customer receipts only. Orders are priced by the server; if its total differs from the
  one shown offline, `total_differs` is set and `server_total` holds the valid amount.
- On Android the bundled Mozilla roots (plus `extra_ca_pem`) are trusted, not the system store.
