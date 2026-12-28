# Integration report

Checks the orchestrator ran itself, with what they showed. CI has never run on GitHub: there is no pull request yet.

| Date | Check | Result |
|---|---|---|
| 2026-12-28 | `cargo test --workspace`, clippy with warnings denied, fmt (M-01, S-01, O-01 merged) | pass |
| 2026-12-28 | Marketing: ruff, mypy, pytest | pass, 159 tests |
| 2026-12-28 | Eight concurrent sales of five units | never oversold |
| 2026-12-28 | Compose stack without the web container: migrate, API, marketing API, worker | starts; migration exits 0 |
| 2026-12-28 | Token issued by the API used on the marketing service | accepted; 401 without it |
| 2026-12-28 | Application database role in the container | not superuser, does not bypass row security |
| 2026-12-28 | Backup in the container, restore to a new database, sign in on it | works |
| 2026-12-28 | Web: lint, types, build, unit tests | pass, 69 tests |
| 2026-12-28 | `smoke/live.mjs` on the full compose stack (production build, secure cookies): workflows 1, 2 and sandbox 5 | 17 of 17 at desktop width (twice) and phone width; journal balanced, no negative stock, no server errors |

## Defects found while integrating
| Defect | Fix |
|---|---|
| OpenAPI listed enum values by Rust name, not the value sent | fixed in `text_enum!`, with a test |
| GST charged by, and input credit booked for, a business without a GSTIN | decision 14, on server and offline |
| Pull cursors silently skipped changes after a restore | database epoch and `SYNC_RESET` |
| Devices missed customer balance changes | migration 0005 |
| Input GST booked for unregistered suppliers | no GST on those purchases |
| Docker had no settings template; the development one allows signup and insecure cookies | `infrastructure/docker/env.example` |
| `.env.marketing` and backups could have been committed | ignored by git and Docker |
| Backup files were readable by every user of the machine | owner only |
| CI skipped web lint and tests, and compared `openapi.json` byte for byte | corrected; not yet run on GitHub |
| Web forms violated the content security policy (blocked, no effect on users) | zod runs without generated code |
| Credit notes made before migration 0006 count as advance twice | none needed: nothing was deployed before 0006 |

## Not verified
New web screens in the dark theme and with the accessibility scan; offline engine against the real server; Android and Windows builds; any real provider.
