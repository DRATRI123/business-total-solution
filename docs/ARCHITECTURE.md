# Architecture

```mermaid
flowchart LR
  subgraph Clients
    W[admin-web<br/>React]
    F[Tauri app<br/>MR + POS<br/>desktop / Android]
    P[portals, storefront<br/>later]
  end
  F --- O[(offline-core<br/>SQLite + outbox)]
  W -->|/api/v1| R
  O -->|sync push / pull| R
  W -->|/api/marketing/v1| M
  R[rust-core<br/>Axum modular monolith] --> DB[(PostgreSQL<br/>RLS per tenant)]
  M[python-services<br/>marketing + insights] --> DB
  M --> X[Email / SMS / WhatsApp providers]
  D[crates/domain<br/>GST, pricing, credit, FEFO] -.compiled into.- R
  D -.compiled into.- O
```

| Layer | Path | Rule |
|---|---|---|
| Business rules | `crates/domain` | Pure functions. Money, tax, price and batch selection exist only here. |
| Wire contract | `crates/contracts` | All request/response types; OpenAPI and TypeScript are generated from it. |
| Kernel | `backend/rust-core/src/kernel` | Only writer of stock, journal, numbering, audit, idempotency. |
| Modules | `backend/rust-core/src/<module>` | HTTP + SQL for one area. Depend on the kernel, not on each other's internals. |
| Offline | `crates/offline-core` | SQLite store, outbox and sync engine; no UI. |
| Marketing | `backend/python-services` | Separate process because it is slow, scheduled and talks to third parties. |

**Tenancy.** Each request runs in a transaction with `app.org_id` set. Row level security (forced, non-superuser role)
filters every table, and composite `(organization_id, id)` foreign keys stop cross-tenant references.

**Auth.** 15-minute HS256 access token; rotating single-use refresh token with reuse detection. Role and active flag are
read per request, so revocation is immediate.

**Offline.** See `contracts/WORKFLOWS.md`. The pull cursor is based on transaction ids below the oldest running
transaction, so a slow commit can never be skipped.

**Scaling limits, in the order they will be hit.** (1) The login rate limiter is per process: move to Redis before
running several API replicas. (2) Invoice numbering serializes invoice commits per organization, by design (gapless).
(3) Dashboard aggregates are computed live: add summary tables when invoices reach the millions.
