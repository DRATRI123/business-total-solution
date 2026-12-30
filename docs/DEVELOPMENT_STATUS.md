# Development status

As of 2026-12-28. "Verified" means the orchestrator ran the check; evidence is in [INTEGRATION_REPORT.md](INTEGRATION_REPORT.md).

| Area | State |
|---|---|
| Accounts, roles, tenant isolation, audit | API verified |
| Products, prices, customers, suppliers, warehouses | API verified |
| Stock, batches and expiry, purchasing, transfers | API verified |
| Orders, GST invoices, returns, payments, advances, refunds | API verified |
| Journal, trial balance, GST summary, aging, dashboard | API verified |
| Offline engine | Verified against the real server |
| Marketing | Verified in sandbox mode; no real message has ever been sent |
| Docker: web, database, API, marketing, backup, restore | Verified running |
| Guided server installation, daily backup, update | Verified in Docker with a local certificate; not yet on a rented server with a real domain |
| Admin web app | Verified in a browser on the production build, desktop and phone width |
| Independent QA and security review | Done; 11 defects fixed; two more reviews of the fixes, the last including the Windows program and the server scripts; what they found is fixed except one low item (QA_REPORT.md) |
| Field and offline POS app (`apps/field`) | Verified on Linux in the real window; receipt printing untested |
| Android app | Built (64-bit, Android 8+); sign-in, key store, bill, sync and restart verified in an emulator; screens and real phones untested |
| Single program for one Windows PC (`apps/local`) | Built and used on Windows by GitHub Actions (sale, restart, crash, backup, restore); no marketing, no other devices |
| Windows build of the field app | Never built |
| Schemes, debit notes, inter-state transfer invoices | Not started |
| Portals, online store | Not started |
| Payment gateway, courier, e-invoice, e-way bill, Tally, Shopify | Not started; need your accounts |

## Known limits
- Two installations registered as the same till would share one invoice series.
- The change feed that devices download grows without pruning.
- After restoring a backup, bills synced since that backup are not sent again by the devices.
- The login rate limiter is per server process.
- Devices do not receive changes newer than the oldest open database transaction. A stuck transaction delays sync, and a first
  sync then finishes without the newest products, so watch for long transactions.
- If the answer to registering a till is lost, trying again registers a second till.
- A blocked customer's order is refused in the field app, but the server accepts it and stops it at approval.

## Needs the owner
- An accountant must confirm the GST treatment before real use, especially when input credit is claimed (decision 12).
- The earlier BusinessOS specification mentioned in the brief was never received (decision 1).
