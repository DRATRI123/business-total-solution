#!/usr/bin/env bash
# Dumps the database and proves the dump restores. Usage: backup.sh <directory> [keep-days]
# Needs PGHOST/PGUSER/PGPASSWORD (or a PG service) for a role that bypasses row level security,
# i.e. `postgres`: under the application role a dump would be refused.
set -euo pipefail
umask 077 # a dump holds all business data
dir=${1:?usage: backup.sh <directory> [keep-days]}
keep=${2:-14}
db=${PGDATABASE:-businessos}
mkdir -p "$dir"
file="$dir/$db-$(date -u +%Y%m%dT%H%M%SZ).dump"
# What a failed run left behind; a run that was killed could not tidy up.
find "$dir" -name "$db-*.dump.partial" -mmin +1440 -delete
trap 'rm -f "$file.partial"' EXIT
pg_dump --format=custom --file="$file.partial" "$db"

check="${db}_restore_check_$$"
createdb "$check"
trap 'rm -f "$file.partial"; dropdb --if-exists "$check"' EXIT
pg_restore --exit-on-error --no-owner --dbname="$check" "$file.partial"
for table in organizations invoices journal_lines stock_movements; do
  want=$(pg_restore --data-only --table="$table" --file=- "$file.partial" | awk '/^COPY /{c=1;next} /^\\\.$/{c=0} c{n++} END{print n+0}')
  got=$(psql -XAtd "$check" -c "SELECT count(*) FROM $table")
  [[ $want == "$got" ]] || { echo "restore check failed: $table has $got of $want rows" >&2; exit 1; }
done
unbalanced=$(psql -XAtd "$check" -c "SELECT count(*) FROM (SELECT 1 FROM journal_lines GROUP BY entry_id HAVING sum(debit)<>sum(credit)) x")
[[ $unbalanced == 0 ]] || { echo "restore check failed: $unbalanced unbalanced journal entries" >&2; exit 1; }

mv "$file.partial" "$file"
find "$dir" -name "$db-*.dump" -mtime "+$keep" -delete
echo "verified backup: $file"
