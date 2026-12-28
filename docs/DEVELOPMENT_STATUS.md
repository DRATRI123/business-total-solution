# Development status

As of 2026-12-28. "Verified" means the orchestrator ran the check; evidence is in [INTEGRATION_REPORT.md](INTEGRATION_REPORT.md).

| Area | State |
|---|---|
| Accounts, roles, tenant isolation, audit | API verified |
| Products, prices, customers, suppliers, warehouses | API verified |
| Stock, batches and expiry, purchasing, transfers | API verified |
| Orders, GST invoices, returns, payments, advances, refunds | API verified |
| Journal, trial balance, GST summary, aging, dashboard | API verified |
| Offline engine | Tested against a simulated server only |
| Marketing | Verified in sandbox mode; no real message has ever been sent |
| Docker: web, database, API, marketing, backup, restore | Verified running |
| Admin web app | Verified in a browser on the production build, desktop and phone width |
| Independent QA and security review | In progress |
| MR app, offline POS app, desktop, Android | In progress |
| Schemes, debit notes, inter-state transfer invoices | Not started |
| Portals, online store | Not started |
| Payment gateway, courier, e-invoice, e-way bill, Tally, Shopify | Not started; need your accounts |

## Known limits
- Two installations registered as the same till would share one invoice series.
- The change feed that devices download grows without pruning.
- After restoring a backup, bills synced since that backup are not sent again by the devices.
- The login rate limiter is per server process.

- A business without a GSTIN is still charged GST on its invoices; an unregistered seller may not collect it. **Do not
  invoice without a GSTIN until this is fixed.**

## Needs the owner
- An accountant must confirm the GST treatment before real use, especially when input credit is claimed (decision 12).
- The earlier BusinessOS specification mentioned in the brief was never received (decision 1).
