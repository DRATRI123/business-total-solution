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

## Defects found while integrating
| Defect | Fix |
|---|---|
| OpenAPI listed enum values by Rust name, not the value sent | fixed in `text_enum!`, with a test |
| Pull cursors silently skipped changes after a restore | database epoch and `SYNC_RESET` |
| Devices missed customer balance changes | migration 0005 |
| Input GST booked for unregistered suppliers | no GST on those purchases |
| Docker had no settings template; the development one allows signup and insecure cookies | `infrastructure/docker/env.example` |
| `.env.marketing` and backups could have been committed | ignored by git and Docker |
| Backup files were readable by every user of the machine | owner only |
| CI skipped web lint and tests, and compared `openapi.json` byte for byte | corrected; not yet run on GitHub |

## Not verified
Web container; browser workflows; offline engine against the real server; Android and Windows builds; any real provider.
