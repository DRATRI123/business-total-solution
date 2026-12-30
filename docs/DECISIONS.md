# Decisions

| # | Decision | Why |
|---|---|---|
| 1 | The "previously supplied BusinessOS specification" was not in the repository. The master prompt is the requirements source. | Supply the document and the board will be reconciled against it. |
| 2 | Contracts are Rust types, not hand-written OpenAPI. | One definition compiled into server and offline client, generated for TypeScript. Drift fails the build. |
| 3 | Row level security plus composite foreign keys. | A forgotten `WHERE` cannot leak another tenant's data. |
| 4 | Double-entry journal from day one; customer and supplier ledgers are views of it. | Ledgers cannot disagree with accounts. |
| 5 | MR app, POS and desktop are one Tauri application whose screens follow the user's permissions, not three. | Same offline engine and UI; Tauri builds desktop and Android from one project. |
| 6 | Offline POS bills are accepted even when stock is short. | The goods have already left the shop; refusing would falsify stock and tax records. |
| 7 | GST rates are data on products, not constants. | Rates change by notification. |
| 8 | No Redis and no Go service yet. | Nothing needs them (see scaling limits in ARCHITECTURE.md). |
| 9 | Goods receipt also books the supplier bill. | Matches how small distributors work; split later if bills arrive separately. |
| 10 | Pull cursors carry a database epoch (`epoch:txid:seq`); a restore changes it and clients get SYNC_RESET. Affects agents 05, 06. | Transaction ids restart in a restored cluster, so old cursors would silently skip changes. |
| 11 | Purchases from suppliers without a GSTIN carry no GST. | An unregistered supplier cannot charge it, so booking input credit would overstate the claim. |
| 12 | Goods receipts post on the day received, not the supplier's invoice date. | A closed period never changes. Have your accountant confirm the input-credit timing. |
| 13 | Invoices carry the GSTIN of the warehouse's state; stock transfers between states are refused for now. | An inter-state transfer between registrations needs its own tax invoice. |
| 14 | A seller without a GSTIN charges no GST and claims no input credit. Affects agents 04, 06, 07, 10. | An unregistered business may not collect GST (CGST Act, section 32). |
| 15 | One closing date per organization, checked in `ledger::post`; 31 days of backdating without `accounting.read`. Affects agents 04, 05, 06, 07. | A closed period must not change; tills and field staff still need time to sync. |
| 16 | Pull cursors also carry the readable entities (`epoch:txid:seq:entities`); extends decision 10. | Newly granted records are older than the cursor and would never arrive. |
| 17 | Offline bills that differ from the server are booked and written to the audit log, not refused. | The goods have left the shop; a refused bill would leave stock and cash wrong. |
| 18 | Stock balances store their book value; `kernel::stock` takes and returns amounts, not unit costs. Affects agents 04, 05, 06. | Rounding per movement left value on empty shelves and hid real differences between stock and ledger. |
| 19 | Migration 0007 was changed after it was pushed to the pull request, before anything was deployed. A development database that already has it must be created again. | As pushed, it stopped on databases with repeated supplier invoices. From the first release on, migrations are never edited. |
| 20 | `apps/local` puts PostgreSQL, the server and the web app into one Windows program that listens on 127.0.0.1 only. No marketing service, no other devices. | The owner wants to run it on one PC without Docker. It is the same server and database, so nothing is written twice. |
