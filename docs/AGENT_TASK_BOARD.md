# Task board

Statuses: BACKLOG, READY, IN_PROGRESS, BLOCKED, REVIEW, TESTING, COMPLETED. Only Agent 00 sets COMPLETED, after checking the code and running the tests. File ownership: `AGENT_ASSIGNMENTS.md`.

| ID | Task | Agent | Depends on | Status | Done when | Reviewer |
|---|---|---|---|---|---|---|
| F-01 | Schema, RLS, immutability | 00/02 | | COMPLETED | migrations apply; isolation tests pass | 10 |
| F-02 | Shared domain rules | 00 | | COMPLETED | tax invariants hold in tests | 10 |
| F-03 | Contracts, kernel, authentication | 00/03 | F-01, F-02 | COMPLETED | kernel and auth tests pass | 10 |
| M-01 | Masters, stock, purchasing, reports APIs | 03 | F-03 | IN_PROGRESS | routes tested; books consistent | 00, 10 |
| S-01 | Orders, invoices, returns, payments, POS, sync APIs | 05 | F-03 | IN_PROGRESS | lifecycle and replay tests pass | 00, 10 |
| W-01 | Admin web | 04 | F-03 | IN_PROGRESS | works against the real API | 00, 10 |
| O-01 | Offline engine | 06 | F-02, F-03 | IN_PROGRESS | crash and lost-response tests pass | 00, 10 |
| K-01 | Marketing service | 08 | F-01 | IN_PROGRESS | exactly-once and consent tests pass | 00, 10 |
| D-01 | Docker, CI, backup/restore, dev script | 11 | | IN_PROGRESS | images build; restore verified | 00 |
| I-01 | Integration of M, S, W, K | 00 | M-01, S-01, W-01, K-01 | BACKLOG | browser runs workflows 1 and 2 on the real stack | 10 |
| A-01 | Tauri app: MR + offline POS | 07 | O-01, S-01 | BACKLOG | offline sale syncs to the server | 10 |
| Q-01 | Independent QA and security review | 10 | I-01 | BACKLOG | findings fixed or listed | 00 |
| N-01 | Schemes, debit notes, approval rules | 05 | I-01 | BACKLOG | | |
| N-02 | Distributor and customer portals | 04, 03 | I-01 | BACKLOG | | |
| N-03 | Ecommerce storefront and checkout | 04, 03 | N-02 | BACKLOG | | |
| N-04 | Payment gateway, courier, e-invoice, e-way bill, Tally, Shopify | 09 | I-01 | BACKLOG | sandbox verified; production needs your accounts | |
