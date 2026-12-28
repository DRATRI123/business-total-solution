#!/usr/bin/env bash
# Runs the whole stack from source: API :8080, marketing :8090, web :5173. Ctrl-C stops all.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ ! -f .env ]]; then
  sed "s/^JWT_SECRET=.*/JWT_SECRET=$(openssl rand -hex 32)/" .env.example > .env
  echo "created .env"
fi
set -a
# shellcheck disable=SC1091
source .env
set +a
cargo build -p businessos-server
./target/debug/businessos-server migrate
[[ -d node_modules ]] || pnpm install
trap 'kill 0' EXIT
./target/debug/businessos-server serve &
(cd backend/python-services && exec uv run businessos-api) &
(cd backend/python-services && exec uv run businessos-worker) &
pnpm --filter admin-web dev &
wait -n
