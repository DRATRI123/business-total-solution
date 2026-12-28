# Agent ownership

An agent edits only the paths it owns. Anything else is requested in its completion report.

| Agent | Owns |
|---|---|
| 00 Orchestrator (also 01, 02, 11) | `docs/`, `crates/domain`, `crates/contracts`, `database/`, `backend/rust-core/src/{kernel,auth,*.rs}`, `infrastructure/`, `.github/`, root files |
| 03 Rust core | `backend/rust-core/src/{organizations,products,pricing,parties,warehouses,inventory,purchases,accounting,reports}`, `tests/masters_*.rs` |
| 05 Sales and ERP | `backend/rust-core/src/{sales,invoicing,payments,visits,sync}`, `tests/sales_*.rs` |
| 04 Frontend | `apps/admin-web`, `packages/` |
| 06 Offline | `crates/offline-core` |
| 07 Desktop / POS / MR app | `apps/field` |
| 08 Marketing | `backend/python-services` |
| 09 Integrations | not started |
| 10 QA and security | `tests/`, `docs/QA_REPORT.md` |
