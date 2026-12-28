from typing import Any, get_args
from uuid import UUID

import psycopg
from fastapi import APIRouter, Response

from .. import segments
from ..contacts import Channel
from ..db import many, maybe_one, one
from ..errors import invalid_state, not_found
from ..ids import uuid7
from ..schemas import Page, Preview, PreviewRequest, Segment, SegmentInput
from .deps import Listing, Manager, Reader

router = APIRouter(prefix="/segments", tags=["segments"])


@router.get("", response_model=Page[Segment])
async def list_segments(ctx: Reader, page: Listing) -> Any:
    async with ctx.tx() as conn:
        rows = await many(
            conn,
            "SELECT id, name, rules, created_by, created_at FROM segments WHERE name ILIKE %s"
            " ORDER BY id DESC LIMIT %s OFFSET %s",
            (page.pattern, page.per_page, page.offset),
        )
        total = await one(conn, "SELECT count(*) AS n FROM segments WHERE name ILIKE %s", (page.pattern,))
    return page.page_of(rows, total["n"])


@router.post("", response_model=Segment, status_code=201)
async def create_segment(ctx: Manager, body: SegmentInput) -> Any:
    async with ctx.tx() as conn:
        return await one(
            conn,
            "INSERT INTO segments (id, organization_id, name, rules, created_by)"
            " VALUES (%s, %s, %s, %s, %s) RETURNING id, name, rules, created_by, created_at",
            (uuid7(), ctx.session.org, body.name, body.rules.json_value(), ctx.session.user),
        )


@router.post("/preview", response_model=Preview)
async def preview(ctx: Reader, body: PreviewRequest) -> Any:
    country_code = ctx.state.settings.default_country_code
    async with ctx.tx() as conn:
        people = await segments.members(conn, body.rules)
        channels: tuple[Channel, ...] = (body.channel,) if body.channel else get_args(Channel.__value__)
        reached = {
            person.id
            for channel in channels
            for person, _ in await segments.reachable(conn, people, channel, country_code)
        }
    return {
        "total": len(people),
        "reachable": len(reached),
        "sample": [{"party_id": p.id, "name": p.name} for p in people[:10]],
    }


@router.put("/{segment_id}", response_model=Segment)
async def update_segment(ctx: Manager, segment_id: UUID, body: SegmentInput) -> Any:
    async with ctx.tx() as conn:
        row = await maybe_one(
            conn,
            "UPDATE segments SET name = %s, rules = %s WHERE id = %s"
            " RETURNING id, name, rules, created_by, created_at",
            (body.name, body.rules.json_value(), segment_id),
        )
    if row is None:
        raise not_found("segment")
    return row


@router.delete("/{segment_id}", status_code=204, response_class=Response)
async def delete_segment(ctx: Manager, segment_id: UUID) -> None:
    try:
        async with ctx.tx() as conn:
            cur = await conn.execute("DELETE FROM segments WHERE id = %s", (segment_id,))
    except psycopg.errors.ForeignKeyViolation:
        raise invalid_state("the segment is used by a campaign") from None
    if cur.rowcount == 0:
        raise not_found("segment")
