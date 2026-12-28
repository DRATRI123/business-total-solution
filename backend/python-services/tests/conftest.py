import os
from collections.abc import AsyncIterator, Callable, Iterator
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit
from uuid import uuid4

import httpx
import psycopg
import pytest
from aiosmtpd.controller import Controller
from psycopg import sql

from businessos_services.api.app import create_app
from businessos_services.config import Settings
from businessos_services.db import Database
from businessos_services.providers.registry import Providers, build_providers

from .factory import JWT_SECRET, Inbox, Org, create_org

ADMIN_URL = os.environ.get("TEST_DATABASE_URL", "postgres://businessos:businessos@localhost:5432/businessos")
MIGRATIONS = Path(__file__).parents[3] / "database" / "migrations"


@pytest.fixture(scope="session")
def database_url() -> Iterator[str]:
    name = f"marketing_test_{uuid4().hex[:12]}"
    with psycopg.connect(ADMIN_URL, autocommit=True) as admin:
        admin.execute(sql.SQL("CREATE DATABASE {}").format(sql.Identifier(name)))
    url = urlunsplit(urlsplit(ADMIN_URL)._replace(path=f"/{name}"))
    try:
        with psycopg.connect(url) as conn:
            for migration in sorted(MIGRATIONS.glob("*.sql")):
                conn.execute(migration.read_bytes())
        yield url
    finally:
        with psycopg.connect(ADMIN_URL, autocommit=True) as admin:
            admin.execute(sql.SQL("DROP DATABASE {} WITH (FORCE)").format(sql.Identifier(name)))


@pytest.fixture(scope="session")
async def db(database_url: str) -> AsyncIterator[Database]:
    async with Database(database_url, 20) as database:
        yield database


type MakeSettings = Callable[..., Settings]


@pytest.fixture
def make_settings(database_url: str, monkeypatch: pytest.MonkeyPatch) -> MakeSettings:
    for key in Settings.model_fields:
        monkeypatch.delenv(key.upper(), raising=False)

    def make(**values: object) -> Settings:
        base: dict[str, object] = {
            "database_url": database_url,
            "jwt_secret": JWT_SECRET,
            "allowed_origins": "http://localhost:5173",
            "marketing_public_url": "https://shop.example",
            "email_rate_per_second": 1000,
            "sms_rate_per_second": 1000,
            "whatsapp_rate_per_second": 1000,
            "worker_retry_base_seconds": 0,
        }
        return Settings.model_validate({**base, **values})

    return make


@pytest.fixture
def settings(make_settings: MakeSettings) -> Settings:
    return make_settings()


type MakeClient = Callable[..., httpx.AsyncClient]


@pytest.fixture
async def make_client(db: Database) -> AsyncIterator[MakeClient]:
    clients = []

    def make(settings: Settings, providers: Providers | None = None) -> httpx.AsyncClient:
        app = create_app(settings, db, providers or build_providers(settings))
        client = httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app), base_url="http://test/api/marketing/v1"
        )
        clients.append(client)
        return client

    yield make
    for client in clients:
        await client.aclose()


@pytest.fixture
def client(make_client: MakeClient, settings: Settings) -> httpx.AsyncClient:
    return make_client(settings)


@pytest.fixture
async def org(db: Database) -> AsyncIterator[Org]:
    created = await create_org(db)
    yield created
    await created.retire()


@pytest.fixture
async def other_org(db: Database) -> AsyncIterator[Org]:
    created = await create_org(db)
    yield created
    await created.retire()


@pytest.fixture
def smtp(unused_tcp_port: int) -> Iterator[tuple[Inbox, int]]:
    inbox = Inbox()
    controller = Controller(inbox, hostname="127.0.0.1", port=unused_tcp_port)
    controller.start()
    yield inbox, unused_tcp_port
    controller.stop()
