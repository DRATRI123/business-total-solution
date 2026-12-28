# Project master plan

Requirements come from the owner's master prompt. Task detail and status live on [AGENT_TASK_BOARD.md](AGENT_TASK_BOARD.md).

| Stage | Scope | Tasks | Exit check |
|---|---|---|---|
| 0 Planning | architecture, contracts, ownership | F-01..F-03 | contracts compile into server and clients |
| 1 Foundation | auth, roles, tenancy, audit | F-01..F-03 | isolation and token tests pass |
| 2 Masters | products, prices, parties, warehouses | M-01, W-01 | managed from the browser |
| 3 Sales and stock | orders, batches, purchasing, transfers | M-01, S-01 | no overselling under concurrency |
| 4 Billing and finance | GST invoices, returns, payments, journal, reports | S-01, M-01 | trial balance always zero |
| 5 Field and offline | offline engine, POS, MR app, Android, desktop | O-01, A-01 | offline bill reaches the server exactly once |
| 6 Marketing | consent, segments, campaigns, attribution | K-01 | no message sent twice |
| 7 Ecommerce and integrations | portals, storefront, gateway, courier, e-invoice | N-01..N-04 | each verified in the provider's sandbox |
| 8 Production | QA, security, performance, deployment | Q-01, D-01, I-01 | six workflows pass end to end |

## The six workflows
| # | Workflow | Needs |
|---|---|---|
| 1 | Retail sale | I-01 |
| 2 | Distributor order to payment | I-01 |
| 3 | MR field sale | A-01 |
| 4 | Ecommerce order | N-03, N-04 |
| 5 | Marketing campaign | I-01; real sending needs provider accounts |
| 6 | Offline POS | A-01 |

## Quality gates
Every merge: builds, formatting, lints, types (A); unit tests (B); integration tests on real PostgreSQL (C); security review
of the change (D); contract matches code (E); checked by Agent 00, not just reported (F).
