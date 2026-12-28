from typing import Any
from uuid import UUID

from fastapi import APIRouter, Response

from ..contacts import Channel, normalize
from ..db import many, one
from ..errors import invalid, not_found
from ..ids import uuid7
from ..schemas import Page, Suppression, SuppressionInput
from .deps import Listing, Manager

router = APIRouter(prefix="/suppressions", tags=["suppressions"])


@router.get("", response_model=Page[Suppression])
async def list_suppressions(ctx: Manager, page: Listing, channel: Channel | None = None) -> Any:
    params = {"q": page.pattern, "channel": channel, "limit": page.per_page, "offset": page.offset}
    async with ctx.tx() as conn:
        rows = await many(
            conn,
            "SELECT id, channel, address, reason, created_at FROM suppressions"
            " WHERE address ILIKE %(q)s AND (%(channel)s::text IS NULL OR channel = %(channel)s)"
            " ORDER BY id DESC LIMIT %(limit)s OFFSET %(offset)s",
            params,
        )
        total = await one(
            conn,
            "SELECT count(*) AS n FROM suppressions"
            " WHERE address ILIKE %(q)s AND (%(channel)s::text IS NULL OR channel = %(channel)s)",
            params,
        )
    return page.page_of(rows, total["n"])


@router.post("", response_model=Suppression, status_code=201)
async def create_suppression(ctx: Manager, body: SuppressionInput) -> Any:
    address = normalize(body.channel, body.address, ctx.state.settings.default_country_code)
    if address is None:
        raise invalid("address", "not a valid address for this channel")
    async with ctx.tx() as conn:
        return await one(
            conn,
            "INSERT INTO suppressions (id, organization_id, channel, address, reason)"
            " VALUES (%s, %s, %s, %s, %s) RETURNING id, channel, address, reason, created_at",
            (uuid7(), ctx.session.org, body.channel, address, body.reason),
        )


@router.delete("/{suppression_id}", status_code=204, response_class=Response)
async def delete_suppression(ctx: Manager, suppression_id: UUID) -> None:
    async with ctx.tx() as conn:
        cur = await conn.execute("DELETE FROM suppressions WHERE id = %s", (suppression_id,))
    if cur.rowcount == 0:
        raise not_found("suppression")
