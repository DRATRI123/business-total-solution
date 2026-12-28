from typing import Literal

from .contacts import Channel
from .db import Conn
from .ids import uuid7

type Reason = Literal["unsubscribed", "bounced", "complaint", "manual"]


async def suppress(conn: Conn, channel: Channel, address: str, reason: Reason) -> None:
    """`address` is already normalized. An opt-out or complaint replaces a weaker reason."""
    await conn.execute(
        "INSERT INTO suppressions (id, organization_id, channel, address, reason)"
        " VALUES (%s, app_current_org(), %s, %s, %s)"
        " ON CONFLICT (organization_id, channel, address) DO UPDATE SET reason = excluded.reason"
        " WHERE suppressions.reason IN ('manual', 'bounced')"
        " AND excluded.reason IN ('unsubscribed', 'complaint')",
        (uuid7(), channel, address, reason),
    )
