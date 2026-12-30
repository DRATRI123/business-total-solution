#!/usr/bin/env bash
# Installs BusinessOS on a fresh Ubuntu server, or continues an unfinished installation. Usage: sudo bash install.sh
# Creates the business before the system is reachable, so that sign-up is never open on the internet.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
say() { printf '\n== %s\n' "$*"; }
die() { printf '\nSTOPPED: %s\n' "$*" >&2; exit 1; }
ask() { # ask <variable> <question>
  local v=
  while [[ -z $v ]]; do read -rp "$2: " v || die "no answer given"; done
  printf -v "$1" %s "$v"
}
sql() { docker compose exec -T -e PGUSER=postgres db psql -XAtd "$db_name" -c "$1" </dev/null; }

[[ $EUID == 0 ]] || die "run it with sudo"
# Compiling needs about 4 GB of memory and 15 GB of disk.
free_gb=$(df --output=avail -BG . | tail -1 | tr -dc 0-9)
((free_gb >= 15)) || [[ -f .env ]] || die "only $free_gb GB of disk are free, 15 are needed"

if ! docker compose version &>/dev/null; then
  say "Installing Docker"
  grep -q '^ID=ubuntu' /etc/os-release || die "install Docker with Compose first; this script does it on Ubuntu only"
  apt-get update -q
  DEBIAN_FRONTEND=noninteractive apt-get install -yq docker.io docker-compose-v2 docker-buildx
fi
docker info &>/dev/null || die "Docker is not running"
for tool in curl python3 openssl; do command -v "$tool" >/dev/null || die "$tool is missing"; done

memory_mb=$(awk '/^(MemTotal|SwapTotal)/{s+=$2} END{print int(s/1024)}' /proc/meminfo)
if ((memory_mb < 3800)) && [[ ! -e /swapfile ]]; then
  say "Adding 4 GB of swap, because this server has little memory"
  fallocate -l 4G /swapfile && chmod 600 /swapfile && mkswap /swapfile >/dev/null && swapon /swapfile
  echo '/swapfile none swap sw 0 0' >> /etc/fstab
fi

if [[ ! -f .env ]]; then
  say "Address"
  echo "The name under which the system will be reached, for example erp.example.com. It must already point to this server."
  ask domain "Domain"
  [[ $domain =~ ^[A-Za-z0-9.-]+$ ]] || die "enter only the name, without https:// or /"
  getent ahosts "$domain" >/dev/null || die "$domain does not exist yet. Add an A record with this server's address and try again."
  secret() { openssl rand -hex 32; }
  (
    umask 077
    sed -e "s/^POSTGRES_PASSWORD=.*/POSTGRES_PASSWORD=$(secret)/" -e "s/^APP_DB_PASSWORD=.*/APP_DB_PASSWORD=$(secret)/" \
      -e "s/^JWT_SECRET=.*/JWT_SECRET=$(secret)/" -e "s/^MARKETING_LINK_SECRET=.*/MARKETING_LINK_SECRET=$(secret)/" \
      -e "s/^SITE_ADDRESS=.*/SITE_ADDRESS=$domain/" -e "s|^MARKETING_PUBLIC_URL=.*|MARKETING_PUBLIC_URL=https://$domain|" \
      infrastructure/docker/env.example > .env.new
    mv .env.new .env
  )
fi
setting() { sed -n "s/^$1=//p" .env | tail -1; }
domain=$(setting SITE_ADDRESS)
db_name=$(setting APP_DB_NAME)
db_name=${db_name:-businessos}
[[ -n $domain ]] || die "SITE_ADDRESS in .env is empty"
for key in POSTGRES_PASSWORD APP_DB_PASSWORD JWT_SECRET MARKETING_LINK_SECRET; do
  [[ -n $(setting "$key") ]] || die "$key in .env is empty"
done
[[ $(setting ALLOW_SIGNUP) != true ]] || die "ALLOW_SIGNUP is true in .env; set it to false"

if [[ -z $(docker compose ps -q web) ]] && ss -Hltn '( sport = :80 or sport = :443 )' | grep -q .; then
  die "another program uses port 80 or 443"
fi

say "Building (10 to 30 minutes the first time)"
docker compose build
say "Preparing the database"
docker compose up -d --wait db
docker compose run --rm migrate </dev/null

businesses=$(sql "SELECT count(*) FROM organizations") || die "the database does not answer: docker compose logs db"
[[ $businesses =~ ^[0-9]+$ ]] || die "the database gave an unexpected answer: $businesses"
if [[ $businesses == 0 ]]; then
  say "Your business"
  setup=businessos-setup
  docker rm -f "$setup" &>/dev/null || true
  trap 'docker rm -f "$setup" &>/dev/null || true' EXIT
  # Reachable from this machine only.
  docker compose run -d --no-deps --name "$setup" -p 127.0.0.1:18080:8080 -e ALLOW_SIGNUP=true server </dev/null >/dev/null
  curl -sf --retry 30 --retry-delay 1 --retry-all-errors -o /dev/null http://127.0.0.1:18080/health || die "the server did not start: docker logs $setup"
  while :; do
    ask org "Business name"
    read -rp "GSTIN (empty if not registered): " gstin
    gstin=${gstin^^}
    if [[ -n $gstin ]]; then state=${gstin:0:2}; else ask state "GST state code (two digits, Gujarat is 24)"; fi
    ask name "Your name"
    ask email "Your e-mail, to sign in"
    while :; do
      read -rsp "Password (at least 10 characters): " password && echo
      read -rsp "Password again: " again && echo
      [[ $password == "$again" ]] && break
      echo "They differ. Try again."
    done
    answer=$(org=$org gstin=$gstin state=$state name=$name email=$email password=$password python3 -c '
import json, os
e = os.environ
print(json.dumps({"organization_name": e["org"], "state_code": e["state"], "gstin": e["gstin"] or None,
                  "full_name": e["name"], "email": e["email"], "password": e["password"]}))' |
      curl -s -w '\n%{http_code}' -H 'content-type: application/json' --data-binary @- http://127.0.0.1:18080/api/v1/auth/register)
    [[ ${answer##*$'\n'} == 2* ]] && break
    # Never the whole answer: a successful one holds a session.
    printf '\nNot accepted: %s\nPlease enter it again.\n\n' \
      "$(python3 -c 'import json, sys; print(json.load(sys.stdin)["error"]["message"])' <<<"${answer%$'\n'*}" 2>/dev/null || echo 'the server gave no reason')"
  done
  unset password again answer
  docker rm -f "$setup" >/dev/null
  echo "Created."
fi

say "Starting"
docker compose up -d
cat > /etc/cron.d/businessos <<CRON
# Daily backup at 02:15, kept for 14 days in $root/backups. Written by install.sh.
SHELL=/bin/bash
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
15 2 * * * root cd '$root' && bash infrastructure/scripts/backup-now.sh >> /var/log/businessos-backup.log 2>&1
CRON
chmod 644 /etc/cron.d/businessos
bash infrastructure/scripts/backup-now.sh

say "Checking https://$domain"
for _ in $(seq 60); do
  # "Sign in first" is the right answer, and shows that web server, certificate and API all work.
  if [[ $(curl -s -o /dev/null -w '%{http_code}' "https://$domain/api/v1/auth/me") == 401 ]]; then
    say "Ready: https://$domain"
    echo "Use the same address in the phone app. Save $root/.env in a password manager,"
    echo "and copy $root/backups to another machine regularly."
    exit 0
  fi
  sleep 3
done
docker compose logs --tail 15 web || true
die "the system runs, but https://$domain does not answer. Usually the domain does not point to this server yet, or the
provider's firewall blocks port 80 or 443. The certificate arrives by itself once that is fixed; run this script again to check."
