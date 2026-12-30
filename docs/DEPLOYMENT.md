# Deployment

One Linux server with Docker Compose. Caddy is the only service with public ports; it obtains HTTPS certificates itself.

For a single Windows PC without a server, see `apps/local/README.md` instead.

## What you need
- **A server:** Ubuntu 24.04, 2 processors, 4 GB of memory, 40 GB of disk, with a public address. Choose a data centre in
  India. Any VPS provider will do.
- **A domain name**, for example `erp.yourbusiness.in`. At the domain provider add an **A record** with that name and the
  server's address. This can take up to an hour to work.
- **Open ports:** 80 and 443 for everyone, 22 (SSH) preferably only for you. Many providers have a firewall page for this.

## Install
Sign in to the server with SSH. If the repository is private, `git clone` asks for a GitHub login.

```bash
sudo apt-get update && sudo apt-get install -y git
```

```bash
git clone https://github.com/dratri123/business-total-solution.git businessos
```

```bash
cd businessos && sudo bash infrastructure/scripts/install.sh
```

The installer installs Docker, asks for the domain, creates all secrets, builds the system, asks for your business and
password, starts everything, sets up a daily backup and checks the public address. If it stops, correct what it names and
run it again: it continues and changes no existing setting. Sign-up is never open to the internet.

Then sign in at `https://<your domain>`. The phone app asks for the same address. Create the other users there, each with
their own role.

Marketing sends nothing for real until provider credentials are in `.env.marketing`
(see `backend/python-services/README.md`).

### By hand
Copy `infrastructure/docker/env.example` to `.env` (mode 600), fill it in, and run `docker compose up -d --build`. To create
an organization, set `ALLOW_SIGNUP=true` for as short a time as possible: anyone can do it meanwhile. To try the system
without a domain, leave `SITE_ADDRESS` empty and set `SECURE_COOKIES=false`. Never do this on the internet, and the phone app
cannot use such a server.

## Back up
The installer sets this up for 02:15 every night (`/etc/cron.d/businessos`, log in `/var/log/businessos-backup.log`). The dump
is restored into a temporary database and checked before it counts as a backup. Files older than 14 days are deleted. To
back up now:

```bash
sudo bash infrastructure/scripts/backup-now.sh
```

Files appear in `./backups`. **Copy them to another machine**: they hold all business data, so encrypt them there.
Keep `.env` in a password manager; it is not in the backup.

## Restore
A restore always goes into a new database, so the current one is never overwritten.

```bash
sudo docker compose exec -T -e PGUSER=postgres db bash /scripts/restore.sh /backups/<file>.dump businessos_restored
```

Set `APP_DB_NAME=businessos_restored` in `.env`, then:

```bash
sudo docker compose up -d
```

Offline devices notice the restore and download everything again. Bills they had synced after the backup was taken are
**not** sent again: compare invoice numbers on the tills with the restored server.

## Upgrade
```bash
sudo bash infrastructure/scripts/update.sh
```

This backs up, fetches the new version, builds it while the old one keeps running, and restarts. Migrations run before the
new server starts and are never edited once released.

There is no automatic downgrade: go back by restoring the backup.

## Rotating secrets
- `JWT_SECRET`: everyone signs in again when their 15-minute access token fails. Set `MARKETING_LINK_SECRET` first, since
  it is otherwise derived from this value and old unsubscribe links would break.
- `APP_DB_PASSWORD`: `ALTER ROLE businessos PASSWORD '...'` as `postgres`, then change `.env` and restart.
