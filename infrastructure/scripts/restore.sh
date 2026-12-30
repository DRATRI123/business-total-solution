#!/usr/bin/env bash
# Restores a dump into a NEW database, never over an existing one. Run as `postgres`. Usage: restore.sh <dump> <new-database>
set -euo pipefail
dump=${1:?usage: restore.sh <dump> <new-database>}
target=${2:?usage: restore.sh <dump> <new-database>}
createdb --owner="${APP_ROLE:-businessos}" "$target"
pg_restore --exit-on-error --no-owner --role="${APP_ROLE:-businessos}" --dbname="$target" "$dump"
# As the superuser: row level security would hide every row from the application role.
psql -Xqd "$target" -v ON_ERROR_STOP=1 -c "SELECT sync_begin_new_epoch()" >/dev/null
echo "restored into $target; point DATABASE_URL at it"
