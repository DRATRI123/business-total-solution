#!/usr/bin/env bash
# Backs up the running Docker installation into ./backups and checks the copy. Keeps 14 days.
set -euo pipefail
cd "$(dirname "$0")/../.."
name=$(sed -n 's/^APP_DB_NAME=//p' .env | tail -1)
docker compose exec -T -e PGUSER=postgres -e PGDATABASE="${name:-businessos}" db bash /scripts/backup.sh /backups 14
