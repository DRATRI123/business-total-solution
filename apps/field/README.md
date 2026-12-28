# BusinessOS desktop and field app

One Tauri 2 app for the shop counter (Linux, Windows) and for field staff (Android). The signed-in user's permissions
decide which screens appear. Everything is read from and written to the encrypted store of
[`offline-core`](../../crates/offline-core/README.md); the web view does no money, tax, price or stock arithmetic.

## Run

```
pnpm install
pnpm --filter @businessos/field tauri dev      # needs a server, see docs/DEPLOYMENT.md
```

Sign in with the server's address. Plain `http` is accepted for localhost only, so a phone needs a server with `https`.

Linux needs `libwebkit2gtk-4.1-dev librsvg2-dev libdbus-1-dev`, and at run time a Secret Service such as GNOME Keyring or
KWallet.

## Build

| Platform | Command (in `apps/field`)                                  | State                                                  |
| -------- | ---------------------------------------------------------- | ------------------------------------------------------ |
| Linux    | `pnpm tauri build --bundles deb`                           | debug binary run, debug package made but not installed |
| Windows  | `pnpm tauri build --bundles nsis`, on Windows              | not built yet                                          |
| Android  | see below                                                  | built; tested without its screens, see below           |

### Android

Needs JDK 21, the Android SDK (platform 37, build tools 37) and the NDK, with `ANDROID_HOME`, `NDK_HOME` and `JAVA_HOME`
set, and `rustup target add aarch64-linux-android`. The Android project is `src-tauri/gen/android`; do not run
`tauri android init` again, it would overwrite our changes.

```
pnpm tauri android build --apk --split-per-abi --target aarch64
```

The result is `app/build/outputs/apk/arm64/release/app-arm64-release.apk` in that project, for 64-bit phones from Android 8.
To be installed it must be signed. Create a key with `keytool`, keep it and a backup outside the repository, and describe it
in `src-tauri/gen/android/keystore.properties` (ignored by Git):

```
storeFile=/safe/place/businessos.jks
storePassword=...
keyAlias=...
keyPassword=...
```

Android only updates an app that is signed with the same key. Changing or losing the key means removing the app, and its
unsent records with it.

**Tested** on 2026-12-28 in an emulator (Android 14, x86-64, no hardware acceleration) with a temporary build that called the
app's Rust code directly: sign-in, the Android key store, the encrypted database, a till, an offline-priced bill, sync, and
all of it again after the app was killed.
**Not tested**: the screens on Android (the browser component of that emulator crashes on any page, its own test app
included), and a real phone. Try sign-in, a sale, the keyboard and a restart on a real phone before staff use it.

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
