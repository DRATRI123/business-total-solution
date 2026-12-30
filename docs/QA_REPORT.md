# QA and security report

Independent review by agent 10, 2026-12-28, of `claude/happy-brown-csdix8` at `fb6e7d7` (including decision 14).
Scope: Rust server, shared crates, offline engine, marketing service, migrations, deployment files. Not the web app.

## Status after the fixes

All eleven defects and PERF-1/PERF-2 were fixed by agent 00 after this review, and every test named below now passes. Two
other agents then reviewed the fixes and found the defects listed under "Second review"; those are fixed as well. The
performance figures were not measured again. Still open:

- QA-03, QA-04: tills are not bound to users, so any cashier can still send a bill for another till. Differences are booked
  and recorded in the audit log; there is no review screen for them yet. Using up a till's numbers now takes 1,000 bills, each
  recorded with its user.
- Bills of a till that was offline for more than 31 days are refused unless someone with `accounting.read` is signed in on it.
- PERF-3 and the points under "Low", except `statement_timeout` (now 60 seconds).

### Third review (30 December 2026)
Two reviewers who had not written the code attacked the fixes of the second review, the Windows program and the server scripts.
Their tests stay in the suite (`recheck_*`). All of the following is fixed unless it says otherwise.

| Severity | Finding | Now |
|---|---|---|
| High | Goods sold before they arrived came back at today's average cost, not their own: profit could be overstated | Each such sale learns its real cost (`stock_shortfalls`) |
| High | Windows: a restore cut short by a power failure started an empty business | The next start finishes the restore, or refuses and says where the data is |
| High | Windows: opening any single invoice, product or order failed in version 0.1.0 (found while fixing the others) | Fixed; the normal-use test opens and returns a bill |
| High | Windows: a damaged backup was restored without a word | The checksum is read before anything is moved, and every new backup is read back |
| High | Windows: a wrong PC clock stopped the backups or deleted the new one | Times in the future do not count; the new copy always stays |
| Medium | A bill during a product's first delivery was not matched with it; deliveries and returns could deadlock with bills | All stock work locks its goods first, in one order |
| Medium | Windows: a full disk prevented the start; other files in the backup folder were deleted; no backup before an update | A warning; only our own names, 14 days; always one before an update |
| Medium | Windows: user names in Gujarati or Hindi letters | The plain name of the folder is used; tested on Windows with such a folder |
| Medium | `install.sh` could finish without a business; failed server backups piled up; a failed update could stop the site; any build could be published | Each stops with a message, tidies up, or is refused |
| Low | Returned early sales of batch goods could not be written off or transferred; sign-up stayed open until a restart; incomplete program files | Fixed |
| Low | Books kept before migration 0007 can differ from the stock value by rounding | Listed in the audit log (`stock_value.differs_from_books`); not posted |
| Low | Closing the books during heavy trade makes others wait up to 2.4 s | Open: nothing fails, and closing is rare |

Not covered: a real power cut, a rented server, and `update.sh` against running containers.

## Second review
Tests: `review_money*.rs` and `review_access*.rs` in `backend/rust-core/tests`, `review_access_sync.rs` in `crates/offline-core/tests`.

| Severity | Found | Now |
|---|---|---|
| High | Batch-tracked goods sold before they arrived never met their receipt; cost of goods stayed 0 | What arrives covers them first, whatever the batch |
| High | Migration 0007 stopped when a supplier invoice was booked as `INV-1` and `inv-1` | Old repeats are marked, exempt and listed in the audit log |
| High | 0007 took every open order for one of a registered seller | Decided from the GST on the order |
| High | Hanging up during a login freed its hashing slot | The slot belongs to the running hash; at most 100 wait |
| High | The login limiter stored e-mail texts of up to 2 MB | Refused above 254 characters, purged every minute, capped |
| High | Phones with a cursor from before the upgrade never synced again | Any unreadable cursor starts the sync afresh |
| Medium | Token refresh and password reset could deadlock | Compatible row lock |
| Medium | Existing accountants lacked `accounting.close` | Added by 0007 |
| Medium | Without `products.read` or `inventory.read` a phone kept old customers and stock | It drops them |
| Medium | A misspelt field opened closed books | The field is required |
| Medium | Offline discounts and bills from another warehouse were not in the audit log | Recorded |
| Medium | An offline credit bill over the limit was refused, against decision 17 | Booked and recorded |
| Medium | Dashboard profit and returns used the guessed cost | Real cost |
| Low | Free bills entered closed periods; rounding left value on empty shelves; database failures and IPv6 floods locked users out | Fixed |

The rest of this document is the report as delivered.

**Verdict at the time of review: not ready for real books or a public server.** Tenant isolation, permissions, arithmetic and synchronization held
up. Ten defects are open; six are high. Each has a test that asserts the correct behaviour and therefore fails.

## Defects found

Run one with `cargo test -p businessos-server --test <file> <test>`; QA-09 with `-p businessos-offline-core`. Paths are
relative to `backend/rust-core`.

| Id | Severity | What happens | Failing test | Where | Recommended fix |
|---|---|---|---|---|---|
| QA-01 | High | The login limit is checked before and counted after the password hash. 60 parallel guesses in one window were all verified; the limit is 10. The same requests cost unbounded Argon2 memory and CPU. | `qa_auth parallel_logins_share_the_limit` | `src/auth/routes.rs:257-274`, `src/auth/rate_limit.rs` | Count the attempt atomically before hashing and give it back on success. Limit concurrent hashes with a semaphore. |
| QA-02 | High | There is no closing date. A medical representative posted a receipt dated 2019-05-01 (201), which changed the 2019-20 trial balance. Dates back to 2000 are accepted. Contradicts decision 12. | `qa_money field_staff_cannot_post_into_a_closed_year` | `src/sales/support.rs:66` | Lock date per organization, checked in `ledger::post`; a short backdating limit without a special permission. |
| QA-03 | High | `offline` on `POST /pos/sales` accepts any price, GST rate and date from any cashier. 5 units at 1000 + 18% were sold for 5.00, dated 2019. Differences are returned as warnings to the cashier only; the audit log has nothing. | `qa_money cashiers_cannot_choose_price_and_tax` | `src/invoicing/pos.rs:33-186`, `src/sales/pricing.rs` (`Trust::OfflineBill`) | Save the warnings and show them for review, write them to the audit log, bind the till to users, limit the age of a bill. |
| QA-04 | Medium | Any cashier can send a bill with another till's id and serial 999999. The till can then print no further bill that fiscal year. | `qa_money one_bill_cannot_exhaust_a_tills_numbers` | `src/invoicing/pos.rs:33`, `src/kernel/numbering.rs:24` | Bind the till to users; refuse an implausible jump in the serial. |
| QA-06 | Medium | A supplier's invoice number is unique forever, so the same number next fiscal year is refused (409). `INV-1` and `inv-1` are both booked, which pays a bill twice. The error shows a constraint name: PostgreSQL shortens it, so the friendly text never matches. | `qa_money suppliers_restart_their_numbers_every_year` | `database/migrations/0001_foundation.sql:364`, `src/purchases/receipts.rs:254` | Unique index on supplier, `upper(number)` and fiscal year of the invoice date, with a short explicit name. |
| QA-07 | High | Goods received after an oversold offline bill: the inventory account shows 120 and cost of goods 0, instead of 60 and 60. The difference never clears, so profit is overstated. | `qa_money covering_negative_stock_keeps_the_inventory_account` | `src/kernel/stock.rs:155`, `:228-235` | On receipt, post (new cost - cost used) x quantity that covers the shortfall to cost of goods. |
| QA-08 | Medium | Logout during a token refresh leaves a live session (16 of 25 attempts in one run, 3 of 25 in another). Password reset uses the same pattern in the code. | `qa_auth logout_racing_a_refresh` | `src/auth/tokens.rs:111-132` | Lock the user (or token family) row first, then revoke in a second statement; take the same lock when rotating. |
| QA-09 | High | The pull cursor moves past records the user may not see. After a permission is added, those records never arrive, not even after a new login. A till without `pricing.read` given it later keeps selling at the wrong price. | `real_server newly_granted_records_arrive` | `src/sync/pull.rs:262-280` | Put a hash of the readable entities in the cursor and answer `SYNC_RESET` when it differs. |
| QA-10 | High | Decision 14 is applied when an order is created, not when it is invoiced. GSTIN removed after the order: an invoice **without** GSTIN charges 18.00 GST. GSTIN added after the order: an invoice **with** GSTIN charges 0 on taxable goods. | `qa_money gstin_removed_before_the_invoice`, `gstin_removed_before_the_approval`, `gstin_added_before_the_invoice` | `src/sales/service.rs:208`, `src/invoicing/issue.rs:200` | Refuse approval and invoicing (409) when "registered" changed since the order, or reprice the order. `WORKFLOWS.md` says an order keeps its rate; that line should change too. |
| QA-11 | Medium | The author's Python suite fails 2 of 159 tests since migration 0006, so CI is red. `tests/factory.py` omits `credit_notes.settled_on_invoice`. The service itself is fine: with that column set to 0 all of `test_api.py` passed. | `test_api.py::test_segment_rules_against_purchases`, `test_demand_forecast` | `backend/python-services/tests/factory.py:182` | Add the column to the insert. |

Fixed during the review: **QA-05** (high), a seller without a GSTIN charged GST. Decision 14 fixes it and the test passes.

### Low, seen but without a failing test
- Ten wrong passwords lock the victim's account out too (429 with the right password). This follows from the limit per email.
- An online or synced *order* for a blocked customer is accepted as pending (approval refuses it), while the offline app refuses
  to create one. Bills are refused on both sides.
- From reading only: no `statement_timeout`; duplicate-key messages can show constraint names and reveal that an id exists in
  another organization; a refresh token stays usable for 60 seconds after rotation; no reversal for a bounced cheque;
  users cannot change their own password; a series ends after 999,999 documents.

## Performance

Measured just before decision 14 was merged. Release build on this shared 4-core machine; PostgreSQL 16 with default settings; one organization with 20,000 products, 5,000 customers,
100,000 invoices (300,000 lines), 80,000 payments, 760,000 journal lines (724 MB). One client, median of 7.

| Request | ms | Request | ms |
|---|---|---|---|
| Invoices, first page | 139, then ~750 | Dashboard | 395 |
| Invoices, unpaid parameter sent (ignored) | 826 | Trial balance | 606 |
| Invoices, page 2000 | 847 | Receivables aging | 160 |
| Invoices, search | 443 | GST summary, month / year | 113 / 187 |
| Orders | 181 | Stock list | 175 |
| Payments | 134 | Stock movements | 369 |
| Products / search | 56 / 118 | Visits | 56 |
| Catalog / search | 30 / 125 | Sync pull, 1000 records | 31 |
| Customers / page 100 | 12 / 160 | Sync stock, 20,000 rows | 35 |
| Order, 5 / 50 lines | 4 / 5 | First full pull, 25,002 records | 700 |
| Approve / invoice | 4 / 8 | POS bill, 3 lines | 8 |

Eight parallel clients: 476 orders/s (p95 46 ms), 154 POS bills/s (p95 160 ms, max 307 ms), no errors.

- **PERF-1 (medium). Lists get slower after a few calls.** PostgreSQL switches the cached statement to a generic plan, which cannot
  drop the `$n IS NULL OR ...` filters. For the invoice page query that is 429 ms instead of 5 ms. Running the server with
  `plan_cache_mode=force_custom_plan` in the connection options brought the invoice list from ~750-850 ms to ~125-150 ms and page
  2000 from 847 to 372 ms, and changed little else. Set it in `src/db.rs`.
- **PERF-2 (low). Missing indexes.** With `sales_orders (organization_id, ordered_at DESC)`,
  `payments (organization_id, paid_at DESC, id DESC)` and `visits (organization_id, visited_at DESC)`: orders 194 to 75 ms, payments
  132 to 60 ms, visits 52 to 25 ms.
- **PERF-3 (low).** Most of what remains is the exact `count(*)` on every page and summing the whole ledger for the dashboard and trial
  balance. Both grow with the data; period balances will be needed at several times this size.

## What was checked and held
- **Access.** Every operation in the OpenAPI document: without a session, with every default role and an empty one, and with a second
  organization's ids in paths, bodies and filters, comparing all tables before and after. Colleagues' records and costs stay hidden;
  a user manager cannot raise own rights. The rule table must cover every operation, so a new route fails the test until it is added.
- **Sessions.** Forged, expired, unsigned and foreign-audience tokens; refresh reuse; deactivation; CORS; content types; the limit is
  not avoided by email spelling or `X-Forwarded-For`.
- **Money.** GST against hand calculation, returns and refunds down to zero, the fiscal-year boundary in Indian time, extreme numbers.
- **Decision 14.** Returns of older invoices reverse exactly what was charged, before and after a change. Input credit and stock cost are right
  on both sides. Offline bills around the change are booked as printed with a warning, and tills learn the new GSTIN at session renewal.
- **Parallel work.** Random orders, bills, returns, payments, receipts and transfers from 10 clients x 500 operations, seeds 1 to 4 (seed 4 on
  the merged code): no 5xx, no deadlock, books and stock agree. Repeated and abandoned requests take effect once or not at all.
- **Offline engine against the running server over TCP**, the first time this was done. An offline day reaches the books; 120 documents
  got identical totals on both sides; lost answers cause no duplicates; pulls during changes miss nothing; a restored server is followed; every
  role can sync. About 1,000 damaged payloads each got a verdict, so none blocks a queue. A long write transaction anywhere in the
  database cluster delays when changes become visible, but loses none.
- **Marketing.** Tokens of the real server work, and deactivation there applies at once. Injection in search and segments, forged unsubscribe links and
  webhooks, replays, oversized bodies, and hostile customer text in emails were all handled.
- **Backup and restore** of the 724 MB database with the project's scripts: the verified backup took 32 s, and the restored copy had all invoices.
- **Dependencies.** `pip-audit`: nothing. `cargo audit`: no vulnerabilities; `chrono` (RUSTSEC-2026-0543) and `chrono-tz` (RUSTSEC-2026-0555)
  are marked unmaintained with no fixed version.

## Test results
| Suite | Passed | Failed |
|---|---|---|
| Rust workspace (1 documentation example ignored) | 168 | 11 |
| of these, QA tests | 36 | 11 |
| Python | 162 | 2 |
| of these, QA tests | 5 | 0 |

`cargo fmt`, `clippy -D warnings`, `ruff` and `mypy` are clean. **CI stays red until the defects above are fixed.** Longer random runs:
`QA_OPS=500 QA_CLIENTS=10 QA_SEED=1 cargo test -p businessos-server --test qa_random`. The token test in `test_qa_security.py` is skipped
unless `businessos-server` has been built, which is the case in the Python CI job.

## Not covered
- The web app, and the MR, POS, desktop and Android apps.
- The Docker stack, Caddy and TLS: read, not run. The CI workflow was not run.
- Real email, SMS and WhatsApp providers.
- Several server processes, long soak tests, a full disk or a database failover.
- Dependency licences. GST rules were checked against the documents and by hand, not by an accountant.
