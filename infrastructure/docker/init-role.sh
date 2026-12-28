#!/bin/sh
# The application role must not be a superuser, or row level security would not apply.
set -eu
psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname postgres \
  -v pw="$APP_DB_PASSWORD" <<'SQL'
CREATE ROLE businessos LOGIN NOSUPERUSER NOBYPASSRLS PASSWORD :'pw';
CREATE DATABASE businessos OWNER businessos;
SQL
