#!/usr/bin/env bash
# Backs up, fetches the newest version and restarts. Usage: sudo bash infrastructure/scripts/update.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ $EUID == 0 ]] || { echo "run it with sudo" >&2; exit 1; }
bash infrastructure/scripts/backup-now.sh
# As the owner of the folder: Git refuses to work in someone else's.
runuser -u "$(stat -c %U .)" -- git pull --ff-only
# The old version keeps running while the new one is built.
docker compose build
# If this fails, the old version is still running.
docker compose run --rm migrate </dev/null || { echo "STOPPED: the database was not updated; the old version keeps running" >&2; exit 1; }
docker compose up -d
domain=$(sed -n 's/^SITE_ADDRESS=//p' .env | tail -1)
for _ in $(seq 60); do
  answer=$(curl -s -o /dev/null -w '%{http_code}' "https://$domain/api/v1/auth/me" || true)
  [[ $answer == 401 ]] && break # "sign in first"
  sleep 3
done
[[ $answer == 401 ]] || { echo "STOPPED: https://$domain does not answer after the update: docker compose logs server web" >&2; exit 1; }
docker image prune -f >/dev/null
echo "updated to $(runuser -u "$(stat -c %U .)" -- git log -1 --format='%h of %cd' --date=short)"
