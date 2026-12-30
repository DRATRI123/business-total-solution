# BusinessOS on one computer

One program with everything inside: PostgreSQL, the server and the admin web app. For a single Windows PC, without Docker,
domain or internet. User instructions: [windows/README.txt](windows/README.txt).

**Download:** sign in to GitHub, open the newest green run of
[Windows program](https://github.com/dratri123/business-total-solution/actions/workflows/windows.yml) and take
`BusinessOS-Windows` at the bottom. The batch files in this source folder do not work without that program.

- `payload.py` packs a pinned portable PostgreSQL and the built web app; `build.rs` embeds the archive named by
  `BUSINESSOS_PAYLOAD`. Without it the crate still compiles, for checks.
- At start it unpacks itself once per version, makes the daily backup, starts PostgreSQL and the server on `127.0.0.1` only,
  applies migrations and opens the browser. Passwords are generated on the first start.
- `BUSINESSOS_HOME` moves the data folder, `BUSINESSOS_NO_BROWSER=1` keeps the browser closed.
- PostgreSQL 16 must stay version 16: another major version could not read existing data folders.

The workflow `.github/workflows/windows.yml` builds it on Windows and runs `smoke.py` on the result. To try it on Linux (not as
root, which PostgreSQL refuses):

```
pnpm --filter @businessos/admin-web build
python3 apps/local/payload.py linux /tmp/payload.tar.gz
BUSINESSOS_PAYLOAD=/tmp/payload.tar.gz cargo build -p businessos-local
python3 apps/local/smoke.py target/debug/BusinessOS
```
