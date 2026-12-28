# Deployment

One Linux server with Docker Compose. Caddy is the only service with public ports; it obtains HTTPS certificates itself.

## Install
1. Point your domain at the server and open ports 80 and 443.
2. Create the settings file, then fill it in. Generate every secret separately with `openssl rand -hex 32`.

   ```bash
   cp infrastructure/docker/env.example .env && chmod 600 .env
   ```
3. Set `ALLOW_SIGNUP=true`, start, and create your organization in the browser.

   ```bash
   docker compose up -d --build
   ```
4. **Set `ALLOW_SIGNUP=false` and run the same command again.** Until then anyone can create an organization on your server.

Marketing sends nothing for real until provider credentials are in `.env.marketing`
(see `backend/python-services/README.md`).

To try it without a domain, leave `SITE_ADDRESS` empty and set `SECURE_COOKIES=false`. Never do this on the internet.

## Back up
Run daily from cron. The dump is restored into a temporary database and checked before it counts as a backup.
Files older than 14 days are deleted.

```bash
docker compose exec -T -e PGUSER=postgres db bash /scripts/backup.sh /backups 14
```

Files appear in `./backups`. **Copy them to another machine**: they hold all business data, so encrypt them there.
Keep `.env` in a password manager; it is not in the backup.

## Restore
A restore always goes into a new database, so the current one is never overwritten.

```bash
docker compose exec -T -e PGUSER=postgres db bash /scripts/restore.sh /backups/<file>.dump businessos_restored
```

Set `APP_DB_NAME=businessos_restored` in `.env`, then:

```bash
docker compose up -d
```

Offline devices notice the restore and download everything again. Bills they had synced after the backup was taken are
**not** sent again: compare invoice numbers on the tills with the restored server.

## Upgrade
Back up first. Migrations run before the new server starts and are never edited once released.

```bash
git pull && docker compose up -d --build
```

There is no automatic downgrade: go back by restoring the backup.

## Rotating secrets
- `JWT_SECRET`: everyone signs in again when their 15-minute access token fails. Set `MARKETING_LINK_SECRET` first, since
  it is otherwise derived from this value and old unsubscribe links would break.
- `APP_DB_PASSWORD`: `ALTER ROLE businessos PASSWORD '...'` as `postgres`, then change `.env` and restart.
