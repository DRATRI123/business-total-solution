#!/usr/bin/env bash
# Drives the real app window against a real server: see live.mjs. Needs PostgreSQL on localhost with the role
# businessos (CREATEDB), and: webkit2gtk-driver xvfb dbus gnome-keyring imagemagick.
#   pnpm --filter @businessos/field tauri build --debug --no-bundle && cargo build -p businessos-server
#   pnpm --filter @businessos/field smoke:live
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# A home of its own: the app's data and key store start empty and leave nothing behind.
export HOME=$work XDG_DATA_HOME=$work/data XDG_CONFIG_HOME=$work/config XDG_CACHE_HOME=$work/cache XDG_RUNTIME_DIR=$work/run
mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" && mkdir -m 700 "$XDG_RUNTIME_DIR"
dbus-run-session -- xvfb-run -a -s "-screen 0 1280x900x24" bash -c '
  printf smoke | gnome-keyring-daemon --unlock --components=secrets >/dev/null
  node live.mjs
  status=$?
  # dbus-run-session ends the bus; the daemon notices and exits.
  exit $status'
