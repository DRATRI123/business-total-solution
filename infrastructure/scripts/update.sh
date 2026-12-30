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
docker compose up -d
docker image prune -f >/dev/null
echo "updated to $(runuser -u "$(stat -c %U .)" -- git log -1 --format='%h of %cd' --date=short)"
