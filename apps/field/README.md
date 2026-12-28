# BusinessOS desktop and field app

One Tauri 2 app for the shop counter (Linux, Windows) and for field staff (Android). The signed-in user's permissions
decide which screens appear. Everything is read from and written to the encrypted store of
[`offline-core`](../../crates/offline-core/README.md); the web view does no money, tax, price or stock arithmetic.

## Run

```
pnpm install
pnpm --filter @businessos/field tauri dev      # needs a server, see docs/DEPLOYMENT.md
```

Sign in with the server's address. Plain `http` is accepted for localhost only.

Linux needs `libwebkit2gtk-4.1-dev librsvg2-dev libdbus-1-dev`, and at run time a Secret Service such as GNOME Keyring or
KWallet.

## Build

| Platform | Command (in `apps/field`)                                  | State                                                  |
| -------- | ---------------------------------------------------------- | ------------------------------------------------------ |
| Linux    | `pnpm tauri build --bundles deb`                           | debug binary run, debug package made but not installed |
| Windows  | `pnpm tauri build --bundles nsis`, on Windows              | not built yet                                          |
| Android  | `pnpm tauri android init`, then `pnpm tauri android build` | not built yet                                          |

Android needs the SDK and NDK. After `android init`:

- commit `src-tauri/gen/android`;
- set `android:allowBackup="false"` in its manifest: a restored database would come back without its key;
- try sign-in and a restart on a real phone first, because the key store there has never been run.

## Where things live

| What                         | Where                                                                                           |
| ---------------------------- | ----------------------------------------------------------------------------------------------- |
| Database key, session tokens | key store of the operating system: Secret Service, Windows Credential Manager, Android Keystore |
| Records, products, customers | one encrypted database per server, organization and user, in the app's local data folder        |
| Last server and user id      | `app.json` beside it; not secret                                                                |

Without a key store the app refuses to sign in. If the key is lost, the database cannot be read any more: the app says so
and deletes nothing, but unsent records in it are gone. An open bill is kept in memory only.

## Limits

- A till belongs to one account on one device. Two devices on one till would print the same bill numbers.
- Unsent work gets a warning after 7 days. The server refuses bills and payments older than 31 days without
  `accounting.read`, and everything dated in a closed period.
- A change of role shows when the session renews, within about 15 minutes online.
- Receipts carry no batch or expiry: the server picks the batches when a bill arrives.
- No printing on Android; the receipt is only shown.

## Tests

```
DATABASE_URL=postgres://businessos:businessos@localhost:5432/businessos cargo test -p businessos-field
cargo build -p businessos-server
pnpm --filter @businessos/field tauri build --debug --no-bundle    # after cargo test, which overwrites the binary
pnpm --filter @businessos/field smoke:live
```

`tests/live.rs` runs the Rust side against the real server. `smoke/live.sh` drives the real window and key store against
it, with the connection cut and restored; `SMOKE_SHOTS=<dir>` saves screenshots. `src/shell.test.tsx` mocks the Rust side.
