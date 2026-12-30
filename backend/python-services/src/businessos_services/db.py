from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from typing import Any, Self
from uuid import UUID

from psycopg import AsyncConnection
from psycopg.rows import DictRow, dict_row
from psycopg_pool import AsyncConnectionPool

type Conn = AsyncConnection[DictRow]


class Database:
    def __init__(self, url: str, max_size: int = 10) -> None:
        self._pool: AsyncConnectionPool[Conn] = AsyncConnectionPool(
            url,
            connection_class=AsyncConnection[DictRow],
            kwargs={"row_factory": dict_row, "options": "-c timezone=UTC", "application_name": "marketing"},
            min_size=1,
            max_size=max_size,
            timeout=10,
            check=AsyncConnectionPool.check_connection,
            open=False,
        )

    async def __aenter__(self) -> Self:
        await self._pool.open(wait=True, timeout=15)
        try:
            await self.ensure_rls_applies()
        except BaseException:
            await self._pool.close()
            raise
        return self

    async def __aexit__(self, *_: object) -> None:
        await self._pool.close()

    async def ping(self) -> None:
        async with self._pool.connection() as conn:
            await conn.execute("SELECT 1")

    async def ensure_rls_applies(self) -> None:
        async with self._pool.connection() as conn:
            row = await one(
                conn,
                "SELECT rolsuper OR rolbypassrls AS bypass FROM pg_roles WHERE rolname = current_user",
            )
        if row["bypass"]:
            raise RuntimeError("the database role bypasses row level security; use a plain role")

    @asynccontextmanager
    async def tenant(self, org: UUID, *, statement_timeout: str = "30s") -> AsyncIterator[Conn]:
        """The only way to touch tenant data: one transaction that sees just this organization."""
        async with self._pool.connection() as conn, conn.transaction():
            await conn.execute(
                "SELECT set_config('app.org_id', %s, true), set_config('lock_timeout', '10s', true),"
                " set_config('statement_timeout', %s, true)",
                (str(org), statement_timeout),
            )
            yield conn

    async def organizations(self) -> list[UUID]:
        """app.auth_scope opens organizations, users and refresh tokens only, never business data."""
        async with self._pool.connection() as conn, conn.transaction():
            await conn.execute("SELECT set_config('app.auth_scope', 'on', true)")
            cur = await conn.execute("SELECT id FROM organizations ORDER BY id")
            return [r["id"] for r in await cur.fetchall()]


async def one(conn: Conn, query: Any, params: Any = None) -> dict[str, Any]:
    row = await (await conn.execute(query, params)).fetchone()
    if row is None:
        raise LookupError("expected a row")
    return row


async def maybe_one(conn: Conn, query: Any, params: Any = None) -> dict[str, Any] | None:
    return await (await conn.execute(query, params)).fetchone()


async def many(conn: Conn, query: Any, params: Any = None) -> list[dict[str, Any]]:
    return await (await conn.execute(query, params)).fetchall()
