"""Applies delivery events to messages. Safe to replay and to receive out of order."""

import logging
from dataclasses import dataclass
from typing import Literal
from uuid import UUID

from . import tokens
from .contacts import Channel, normalize
from .db import Conn, Database, maybe_one
from .suppress import Reason, suppress

log = logging.getLogger("marketing.events")

type Kind = Literal[
    "sent",
    "delivered",
    "opened",
    "clicked",
    "hard_bounce",
    "soft_bounce",
    "failed",
    "complaint",
    "unsubscribed",
]

# Event -> (new status, statuses it may replace). A message never moves backwards. A queued message can
# only get here after an attempt that we took for a failure, so the event also prevents a second send;
# `failed` may be our own "outcome unknown".
_STATUS: dict[Kind, tuple[str, list[str]]] = {
    "sent": ("sent", ["queued", "sending", "failed"]),
    "delivered": ("delivered", ["queued", "sending", "sent", "failed"]),
    "opened": ("opened", ["queued", "sending", "sent", "delivered", "failed"]),
    "clicked": ("clicked", ["queued", "sending", "sent", "delivered", "opened", "failed"]),
    "hard_bounce": ("bounced", ["queued", "sending", "sent", "failed"]),
    "failed": ("failed", ["sending", "sent"]),
}
_SUPPRESS: dict[Kind, Reason] = {
    "hard_bounce": "bounced",
    "complaint": "complaint",
    "unsubscribed": "unsubscribed",
}


@dataclass(frozen=True)
class Event:
    kind: Kind
    channel: Channel
    reference: str | None = None
    provider_message_id: str | None = None
    address: str | None = None
    """Only for opt-outs that name no message, such as a plain STOP."""
    detail: str | None = None


class EventHandler:
    def __init__(self, db: Database, link_secret: str, country_code: str) -> None:
        self._db, self._secret, self._country_code = db, link_secret, country_code

    async def apply(self, event: Event) -> bool:
        """False when the event belongs to no message of ours."""
        ref = await self._resolve(event)
        if ref is None:
            log.info("%s event %s matches no message", event.channel, event.kind)
            return False
        async with self._db.tenant(ref.org) as conn:
            row = await maybe_one(
                conn,
                "SELECT m.id, m.recipient FROM campaign_messages m JOIN campaigns c ON c.id = m.campaign_id"
                " WHERE m.id = %s AND c.channel = %s AND NOT m.sandbox AND m.attempts > 0 FOR UPDATE OF m",
                (ref.message, event.channel),
            )
            if row is None:
                return False
            await self._update_status(conn, ref.message, event)
            if reason := _SUPPRESS.get(event.kind):
                await suppress(conn, event.channel, row["recipient"], reason)
        return True

    @staticmethod
    async def _update_status(conn: Conn, message: UUID, event: Event) -> None:
        if event.kind not in _STATUS:
            return
        status, replaces = _STATUS[event.kind]
        error = (
            (event.detail or "reported by the provider")[:500] if status in ("bounced", "failed") else None
        )
        await conn.execute(
            "UPDATE campaign_messages SET status = %s, last_error = %s, sent_at = coalesce(sent_at, now()),"
            " provider_message_id = coalesce(provider_message_id, %s)"
            " WHERE id = %s AND status = ANY(%s)",
            (status, error, event.provider_message_id, message, replaces),
        )

    async def _resolve(self, event: Event) -> tokens.MessageRef | None:
        if event.reference and (ref := tokens.verify(self._secret, "callback", event.reference)):
            return ref
        if event.provider_message_id is not None:
            # Our own email Message-ID carries the reference.
            local = event.provider_message_id.strip("<>").partition("@")[0]
            if ref := tokens.verify(self._secret, "callback", local):
                return ref
            if ref := await self._by_provider_id(event.channel, event.provider_message_id):
                return ref
        if event.kind == "unsubscribed" and event.address:
            address = normalize(event.channel, event.address, self._country_code)
            return await self._latest_to(event.channel, address) if address else None
        return None

    async def _by_provider_id(self, channel: Channel, provider_id: str) -> tokens.MessageRef | None:
        found = []
        for org in await self._db.organizations():
            async with self._db.tenant(org) as conn:
                row = await maybe_one(
                    conn,
                    "SELECT m.id FROM campaign_messages m JOIN campaigns c ON c.id = m.campaign_id"
                    " WHERE m.organization_id = %s AND m.provider_message_id = %s AND c.channel = %s LIMIT 1",
                    (org, provider_id, channel),
                )
            if row:
                found.append(tokens.MessageRef(org, row["id"]))
        return found[0] if len(found) == 1 else None

    async def _latest_to(self, channel: Channel, address: str) -> tokens.MessageRef | None:
        """All organizations share one sender, so a bare STOP answers the last message sent to it."""
        latest, result = None, None
        for org in await self._db.organizations():
            async with self._db.tenant(org) as conn:
                row = await maybe_one(
                    conn,
                    "SELECT m.id, m.sent_at FROM campaign_messages m JOIN campaigns c ON c.id = m.campaign_id"
                    " WHERE m.recipient = %s AND c.channel = %s AND m.sent_at IS NOT NULL"
                    " ORDER BY m.sent_at DESC LIMIT 1",
                    (address, channel),
                )
            if row and (latest is None or row["sent_at"] > latest):
                latest, result = row["sent_at"], tokens.MessageRef(org, row["id"])
        return result
