from datetime import UTC, datetime
from typing import Any, LiteralString
from uuid import UUID

from fastapi import APIRouter

from ..contacts import Channel
from ..db import Conn, many, maybe_one, one
from ..errors import invalid, invalid_state, not_found
from ..ids import uuid7
from ..schemas import (
    Campaign,
    CampaignInput,
    CampaignStatus,
    Message,
    MessageStatus,
    Page,
    ScheduleRequest,
)
from .deps import Context, Listing, Manager, Reader

router = APIRouter(prefix="/campaigns", tags=["campaigns"])

_SELECT: LiteralString = """
SELECT c.id, c.name, c.channel, c.segment_id, s.name AS segment_name, c.subject, c.body, c.status,
  c.scheduled_at, c.started_at, c.completed_at, c.failure_reason, c.created_by, c.created_at, c.updated_at,
  t.any_sandbox, t.any_real, t.stats
FROM campaigns c JOIN segments s ON s.id = c.segment_id
CROSS JOIN LATERAL (
  SELECT bool_or(m.sandbox) AS any_sandbox, bool_or(m.sent_at IS NOT NULL) AS any_real,
    json_build_object(
      'total', count(*),
      'queued', count(*) FILTER (WHERE m.status IN ('queued','sending')),
      'sent', count(*) FILTER (WHERE NOT m.sandbox
        AND (m.sent_at IS NOT NULL OR m.status IN ('sent','delivered','opened','clicked'))),
      'delivered', count(*) FILTER (WHERE NOT m.sandbox AND m.status IN ('delivered','opened','clicked')),
      'opened', count(*) FILTER (WHERE NOT m.sandbox AND m.status IN ('opened','clicked')),
      'clicked', count(*) FILTER (WHERE NOT m.sandbox AND m.status = 'clicked'),
      'bounced', count(*) FILTER (WHERE m.status = 'bounced'),
      'failed', count(*) FILTER (WHERE m.status = 'failed'),
      'suppressed', count(*) FILTER (WHERE m.status = 'suppressed'),
      'simulated', count(*) FILTER (WHERE m.sandbox AND m.status = 'sent')) AS stats
  FROM campaign_messages m WHERE m.organization_id = c.organization_id AND m.campaign_id = c.id
) t
"""


def _present(ctx: Context, row: dict[str, Any]) -> dict[str, Any]:
    provider = ctx.state.providers[row["channel"]]
    sandbox = bool(row["any_sandbox"]) or (not row["any_real"] and provider.sandbox)
    return {**row, "sandbox": sandbox}


async def _load(ctx: Context, conn: Conn, campaign_id: UUID) -> dict[str, Any]:
    row = await maybe_one(conn, _SELECT + " WHERE c.id = %s", (campaign_id,))
    if row is None:
        raise not_found("campaign")
    return _present(ctx, row)


async def _lock(conn: Conn, campaign_id: UUID) -> dict[str, Any]:
    row = await maybe_one(
        conn, "SELECT status, channel, subject FROM campaigns WHERE id = %s FOR UPDATE", (campaign_id,)
    )
    if row is None:
        raise not_found("campaign")
    return row


async def _check_segment(conn: Conn, segment_id: UUID) -> None:
    if await maybe_one(conn, "SELECT 1 FROM segments WHERE id = %s", (segment_id,)) is None:
        raise invalid("segment_id", "no such segment")


@router.get("", response_model=Page[Campaign])
async def list_campaigns(
    ctx: Reader, page: Listing, status: CampaignStatus | None = None, channel: Channel | None = None
) -> Any:
    where: LiteralString = (
        " WHERE c.name ILIKE %(q)s AND (%(status)s::text IS NULL OR c.status = %(status)s)"
        " AND (%(channel)s::text IS NULL OR c.channel = %(channel)s)"
    )
    params = {
        "q": page.pattern,
        "status": status,
        "channel": channel,
        "limit": page.per_page,
        "offset": page.offset,
    }
    async with ctx.tx() as conn:
        rows = await many(
            conn, _SELECT + where + " ORDER BY c.id DESC LIMIT %(limit)s OFFSET %(offset)s", params
        )
        total = await one(conn, "SELECT count(*) AS n FROM campaigns c" + where, params)
    return page.page_of([_present(ctx, r) for r in rows], total["n"])


@router.post("", response_model=Campaign, status_code=201)
async def create_campaign(ctx: Manager, body: CampaignInput) -> Any:
    campaign_id = uuid7()
    async with ctx.tx() as conn:
        await _check_segment(conn, body.segment_id)
        await conn.execute(
            "INSERT INTO campaigns (id, organization_id, name, channel, segment_id, subject, body, created_by)"
            " VALUES (%s, %s, %s, %s, %s, %s, %s, %s)",
            (
                campaign_id,
                ctx.session.org,
                body.name,
                body.channel,
                body.segment_id,
                body.subject,
                body.body,
                ctx.session.user,
            ),
        )
        return await _load(ctx, conn, campaign_id)


@router.get("/{campaign_id}", response_model=Campaign)
async def get_campaign(ctx: Reader, campaign_id: UUID) -> Any:
    async with ctx.tx() as conn:
        return await _load(ctx, conn, campaign_id)


@router.put("/{campaign_id}", response_model=Campaign)
async def update_campaign(ctx: Manager, campaign_id: UUID, body: CampaignInput) -> Any:
    async with ctx.tx() as conn:
        current = await _lock(conn, campaign_id)
        if current["status"] not in ("draft", "scheduled"):
            raise invalid_state(f"a campaign that is {current['status']} cannot be changed")
        await _check_segment(conn, body.segment_id)
        await conn.execute(
            "UPDATE campaigns SET name = %s, channel = %s, segment_id = %s, subject = %s, body = %s WHERE id = %s",
            (body.name, body.channel, body.segment_id, body.subject, body.body, campaign_id),
        )
        return await _load(ctx, conn, campaign_id)


@router.post("/{campaign_id}/schedule", response_model=Campaign)
async def schedule_campaign(ctx: Manager, campaign_id: UUID, body: ScheduleRequest | None = None) -> Any:
    settings = ctx.state.settings
    now = datetime.now(UTC)
    at = max(body.scheduled_at, now) if body and body.scheduled_at else now
    async with ctx.tx() as conn:
        current = await _lock(conn, campaign_id)
        if current["status"] not in ("draft", "scheduled"):
            raise invalid_state(f"a campaign that is {current['status']} cannot be scheduled")
        if (
            current["channel"] == "sms"
            and settings.sms_dlt_entity_id
            and not (current["subject"] or settings.sms_dlt_template_id)
        ):
            raise invalid("subject", "the DLT template id is required to send SMS")
        await conn.execute(
            "UPDATE campaigns SET status = 'scheduled', scheduled_at = %s WHERE id = %s", (at, campaign_id)
        )
        return await _load(ctx, conn, campaign_id)


@router.post("/{campaign_id}/cancel", response_model=Campaign)
async def cancel_campaign(ctx: Manager, campaign_id: UUID) -> Any:
    async with ctx.tx() as conn:
        current = await _lock(conn, campaign_id)
        if current["status"] not in ("draft", "scheduled", "sending"):
            raise invalid_state(f"a campaign that is {current['status']} cannot be cancelled")
        await conn.execute(
            "UPDATE campaigns SET status = 'cancelled', completed_at = now() WHERE id = %s", (campaign_id,)
        )
        # Messages already handed to a provider finish; everything else stops here.
        await conn.execute(
            "UPDATE campaign_messages SET status = 'suppressed', last_error = 'campaign cancelled'"
            " WHERE campaign_id = %s AND status = 'queued'",
            (campaign_id,),
        )
        return await _load(ctx, conn, campaign_id)


@router.get("/{campaign_id}/messages", response_model=Page[Message])
async def list_messages(
    ctx: Reader, campaign_id: UUID, page: Listing, status: MessageStatus | None = None
) -> Any:
    source: LiteralString = (
        " FROM campaign_messages m JOIN parties p ON p.id = m.party_id"
        " WHERE m.campaign_id = %(campaign)s AND (%(status)s::text IS NULL OR m.status = %(status)s)"
        " AND (p.name ILIKE %(q)s OR m.recipient ILIKE %(q)s)"
    )
    params = {
        "campaign": campaign_id,
        "status": status,
        "q": page.pattern,
        "limit": page.per_page,
        "offset": page.offset,
    }
    async with ctx.tx() as conn:
        if await maybe_one(conn, "SELECT 1 FROM campaigns WHERE id = %s", (campaign_id,)) is None:
            raise not_found("campaign")
        rows = await many(
            conn,
            "SELECT m.id, m.campaign_id, m.party_id, p.name AS party_name, m.recipient, m.status, m.sandbox,"
            " m.attempts, CASE WHEN m.status = 'queued' THEN m.next_attempt_at END AS next_attempt_at,"
            " m.provider_message_id, m.last_error, m.sent_at, m.updated_at"
            + source
            + " ORDER BY m.id DESC LIMIT %(limit)s OFFSET %(offset)s",
            params,
        )
        total = await one(conn, "SELECT count(*) AS n" + source, params)
    return page.page_of(rows, total["n"])
