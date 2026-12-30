"""Campaign worker.

Delivery guarantee: at most once. The claim (`sending`) is committed before the provider is called, so
after a crash or a broken connection nobody knows whether the message went out. Such messages become
`failed` with OUTCOME_UNKNOWN and are never resent: a missed offer is better than the same offer twice.
A later delivery event still corrects the status. Only errors that prove the provider did not accept
the message are retried.
"""

import asyncio
import contextlib
import logging
import signal
import time
from dataclasses import dataclass
from datetime import timedelta
from typing import Any, Literal
from uuid import UUID

import psycopg
from pydantic import ValidationError

from . import templates, tokens
from .config import Settings, load_settings
from .contacts import Channel, normalize
from .db import Conn, Database, many, maybe_one
from .ids import uuid7
from .providers.base import OutgoingMessage, PermanentError, TransientError, UnknownOutcomeError
from .providers.registry import Providers, build_providers, close_providers
from .segments import Rules, members, reachable
from .suppress import suppress

log = logging.getLogger("marketing.worker")

MAX_ATTEMPTS = 5
OUTCOME_UNKNOWN = "outcome unknown, not resent to avoid a duplicate"
CHANNELS: tuple[Channel, ...] = ("email", "sms", "whatsapp")


class Throttle:
    """Even spacing per provider inside this process. N workers send up to N times the rate."""

    def __init__(self, per_second: float) -> None:
        self._gap = 1 / per_second
        self._next = 0.0

    @property
    def pause_left(self) -> float:
        return self._next - time.monotonic()

    async def wait(self) -> None:
        slot = max(self._next, time.monotonic())
        self._next = slot + self._gap
        await asyncio.sleep(max(0.0, slot - time.monotonic()))

    def pause(self, seconds: float) -> None:
        self._next = max(self._next, time.monotonic() + seconds)


@dataclass(frozen=True)
class Claim:
    message: OutgoingMessage
    attempt: int


class Worker:
    def __init__(self, settings: Settings, db: Database, providers: Providers) -> None:
        self._settings, self._db, self._providers = settings, db, providers
        self._throttles: dict[Channel, Throttle] = {
            "email": Throttle(settings.email_rate_per_second),
            "sms": Throttle(settings.sms_rate_per_second),
            "whatsapp": Throttle(settings.whatsapp_rate_per_second),
        }
        self.stop = asyncio.Event()

    async def run(self) -> None:
        while not self.stop.is_set():
            try:
                busy = await self.tick()
            except (psycopg.Error, OSError):
                log.exception("database unavailable, trying again")
                busy = False
            if not busy:
                with contextlib.suppress(TimeoutError):
                    await asyncio.wait_for(self.stop.wait(), self._settings.worker_poll_seconds)

    async def tick(self) -> bool:
        """One pass over all organizations. True when there was something to send."""
        busy = False
        for org in await self._db.organizations():
            if self.stop.is_set():
                break
            try:
                await self.recover(org)
                while not self.stop.is_set() and await self.start_due_campaign(org):
                    pass
                sent = await asyncio.gather(*(self.send_batch(org, c) for c in CHANNELS))
                await self.finish_campaigns(org)
                busy = busy or any(sent)
            except Exception:  # one tenant's problem must not stop the others
                log.exception("organization %s failed, trying again later", org)
        return busy

    # ---------------------------------------------------------------- campaign lifecycle

    async def recover(self, org: UUID) -> int:
        async with self._db.tenant(org) as conn:
            cur = await conn.execute(
                "UPDATE campaign_messages SET status = 'failed', last_error = %s"
                " WHERE status = 'sending' AND updated_at < now() - %s",
                (OUTCOME_UNKNOWN, timedelta(seconds=self._settings.worker_stuck_after_seconds)),
            )
        if cur.rowcount:
            log.warning("organization %s: %d interrupted messages marked failed", org, cur.rowcount)
        return cur.rowcount

    async def start_due_campaign(self, org: UUID) -> bool:
        """Freezes the recipients of one due campaign. All or nothing, so it can be repeated."""
        async with self._db.tenant(org, statement_timeout="10min") as conn:
            campaign = await maybe_one(
                conn,
                "SELECT c.id, c.channel, s.rules FROM campaigns c JOIN segments s ON s.id = c.segment_id"
                " WHERE c.status = 'scheduled' AND c.scheduled_at <= now()"
                " ORDER BY c.scheduled_at LIMIT 1 FOR UPDATE OF c SKIP LOCKED",
            )
            if campaign is None:
                return False
            channel: Channel = campaign["channel"]
            try:
                rules = Rules.model_validate(campaign["rules"])
            except ValidationError:
                await self._fail_campaign(conn, campaign["id"], "the segment rules are not valid")
                return True
            people = await reachable(
                conn, await members(conn, rules), channel, self._settings.default_country_code
            )
            if not people:
                await self._fail_campaign(conn, campaign["id"], "no reachable customer in the segment")
                return True
            async with conn.cursor() as cur:
                await cur.executemany(
                    "INSERT INTO campaign_messages (id, organization_id, campaign_id, party_id, recipient)"
                    " VALUES (%s, app_current_org(), %s, %s, %s)"
                    " ON CONFLICT (organization_id, campaign_id, party_id) DO NOTHING",
                    [(uuid7(), campaign["id"], person.id, address) for person, address in people],
                )
            await conn.execute(
                "UPDATE campaigns SET status = 'sending', started_at = now() WHERE id = %s",
                (campaign["id"],),
            )
        log.info("campaign %s started with %d recipients", campaign["id"], len(people))
        return True

    @staticmethod
    async def _fail_campaign(conn: Conn, campaign: UUID, reason: str) -> None:
        await conn.execute(
            "UPDATE campaigns SET status = 'failed', failure_reason = %s, completed_at = now() WHERE id = %s",
            (reason, campaign),
        )
        log.warning("campaign %s failed: %s", campaign, reason)

    async def finish_campaigns(self, org: UUID) -> None:
        async with self._db.tenant(org) as conn:
            await conn.execute(
                "UPDATE campaigns c SET completed_at = now(),"
                " status = CASE WHEN t.failed > 0 AND t.reached = 0 THEN 'failed' ELSE 'completed' END,"
                " failure_reason = CASE WHEN t.failed > 0 AND t.reached = 0"
                "   THEN 'no message could be sent: ' || coalesce(t.error, 'unknown error') END"
                " FROM (SELECT campaign_id,"
                "   count(*) FILTER (WHERE status IN ('queued','sending')) AS open,"
                "   count(*) FILTER (WHERE status = 'failed') AS failed,"
                "   count(*) FILTER (WHERE status IN ('sent','delivered','opened','clicked')) AS reached,"
                "   max(last_error) FILTER (WHERE status = 'failed') AS error"
                "   FROM campaign_messages WHERE campaign_id IN (SELECT id FROM campaigns WHERE status = 'sending')"
                "   GROUP BY campaign_id) t"
                " WHERE t.campaign_id = c.id AND c.status = 'sending' AND t.open = 0"
            )

    # ---------------------------------------------------------------- sending

    async def send_batch(self, org: UUID, channel: Channel, limit: int = 100) -> int:
        """Bounded, so that one big campaign cannot starve the other organizations."""
        remaining, sent = limit, 0

        async def sender() -> None:
            nonlocal remaining, sent
            throttle = self._throttles[channel]
            while remaining > 0 and not self.stop.is_set():
                if throttle.pause_left > 5:
                    return
                remaining -= 1
                try:
                    more = await self._send_one(org, channel, throttle)
                except Exception:  # raising here would cancel the other senders in mid-call
                    log.exception("organization %s: cannot claim %s messages", org, channel)
                    more = False
                if not more:
                    remaining = 0
                    return
                sent += 1

        async with self._db.tenant(org) as conn:
            waiting = await maybe_one(
                conn,
                "SELECT 1 FROM campaign_messages m JOIN campaigns c ON c.id = m.campaign_id"
                " WHERE m.status = 'queued' AND m.next_attempt_at <= now() AND c.status = 'sending'"
                " AND c.channel = %s LIMIT 1",
                (channel,),
            )
        if waiting:
            async with asyncio.TaskGroup() as group:
                for _ in range(self._settings.worker_concurrency):
                    group.create_task(sender())
        return sent

    async def _send_one(self, org: UUID, channel: Channel, throttle: Throttle) -> bool:
        provider = self._providers[channel]
        if not provider.sandbox:
            await throttle.wait()  # before the claim, to keep the time between check and send short
            if self.stop.is_set():
                return False
        claim = await self.claim(org, channel)
        if claim is None:
            return False
        if claim == "suppressed":
            return True
        message, attempt = claim.message, claim.attempt
        try:
            provider_id = await provider.send(message)
        except TransientError as e:
            if e.retry_after:
                throttle.pause(e.retry_after)
            await self._persist(self._retry_or_fail(org, message.id, attempt, str(e), e.retry_after))
        except PermanentError as e:
            await self._persist(self._reject(org, message, attempt, e))
        except UnknownOutcomeError as e:
            await self._persist(self._fail(org, message.id, attempt, f"{OUTCOME_UNKNOWN}: {e}"))
        except Exception as e:
            log.exception("provider %s broke on message %s", provider.name, message.id)
            await self._persist(
                self._fail(org, message.id, attempt, f"{OUTCOME_UNKNOWN}: {type(e).__name__}")
            )
        else:
            await self._persist(self._sent(org, message.id, attempt, provider_id, provider.sandbox))
        return True

    async def claim(self, org: UUID, channel: Channel) -> Claim | Literal["suppressed"] | None:
        """Takes one due message and checks consent, approval and suppression again."""
        async with self._db.tenant(org) as conn:
            row = await maybe_one(
                conn,
                "SELECT m.id, m.recipient, m.attempts, c.subject, c.body, p.name, p.contact_person,"
                " p.status, p.email, p.phone, p.email_opt_in, p.sms_opt_in, p.whatsapp_opt_in,"
                " coalesce(o.legal_name, o.name) AS business_name, o.address AS business_address,"
                " o.email AS business_email,"
                " EXISTS (SELECT 1 FROM suppressions s WHERE s.channel = c.channel"
                "   AND s.address = m.recipient) AS suppressed"
                " FROM campaign_messages m JOIN campaigns c ON c.id = m.campaign_id"
                " JOIN parties p ON p.id = m.party_id JOIN organizations o ON o.id = m.organization_id"
                " WHERE m.status = 'queued' AND m.next_attempt_at <= now()"
                " AND c.status = 'sending' AND c.channel = %s"
                " ORDER BY m.next_attempt_at, m.id LIMIT 1 FOR UPDATE OF m SKIP LOCKED",
                (channel,),
            )
            if row is None:
                return None
            if reason := self._not_allowed(row, channel):
                await conn.execute(
                    "UPDATE campaign_messages SET status = 'suppressed', last_error = %s WHERE id = %s",
                    (reason, row["id"]),
                )
                return "suppressed"
            attempt = row["attempts"] + 1
            await conn.execute(
                "UPDATE campaign_messages SET status = 'sending', attempts = %s WHERE id = %s",
                (attempt, row["id"]),
            )
        return Claim(self._compose(org, channel, row), attempt)

    def _not_allowed(self, row: dict[str, Any], channel: Channel) -> str | None:
        if row["suppressed"]:
            return "address is on the suppression list"
        if row["status"] != "approved":
            return "customer is not approved"
        if not row[f"{channel}_opt_in"]:
            return "customer has not opted in"
        address = row["email"] if channel == "email" else row["phone"]
        if normalize(channel, address, self._settings.default_country_code) != row["recipient"]:
            return "customer address changed"
        return None

    def _compose(self, org: UUID, channel: Channel, row: dict[str, Any]) -> OutgoingMessage:
        variables = templates.values(row["name"], row["contact_person"], row["business_name"])
        ref = tokens.MessageRef(org, row["id"])
        secret, base = self._settings.link_secret, self._settings.marketing_public_url
        token = tokens.sign(secret, "unsubscribe", ref)
        subject = row["subject"]
        return OutgoingMessage(
            id=row["id"],
            channel=channel,
            recipient=row["recipient"],
            subject=templates.render(subject, variables) if channel == "email" and subject else subject,
            text=templates.render(row["body"], variables),
            parameters=templates.positional(row["body"], variables),
            business_name=variables["business_name"],
            business_address=row["business_address"],
            reply_to=row["business_email"],
            unsubscribe_url=f"{base}/api/marketing/v1/unsubscribe/{token}" if base else None,
            reference=tokens.sign(secret, "callback", ref),
        )

    # ---------------------------------------------------------------- results

    async def _persist(self, write: Any) -> None:
        """If the result cannot be stored the message stays `sending` and recover() closes it."""
        try:
            await write
        except (psycopg.Error, OSError):
            log.exception("could not store a send result")

    async def _sent(
        self, org: UUID, message: UUID, attempt: int, provider_id: str | None, sandbox: bool
    ) -> None:
        # A delivery event may already have moved the message on, and recover() may have given up on it.
        async with self._db.tenant(org) as conn:
            await conn.execute(
                "UPDATE campaign_messages SET sandbox = %(sandbox)s,"
                " provider_message_id = coalesce(%(provider_id)s, provider_message_id),"
                " sent_at = CASE WHEN %(sandbox)s THEN NULL ELSE coalesce(sent_at, now()) END,"
                " last_error = CASE WHEN status IN ('sending','failed') THEN NULL ELSE last_error END,"
                " status = CASE WHEN status IN ('sending','failed') THEN 'sent' ELSE status END"
                " WHERE id = %(id)s AND attempts = %(attempt)s AND status <> 'queued'",
                {"id": message, "attempt": attempt, "provider_id": provider_id, "sandbox": sandbox},
            )

    async def _fail(self, org: UUID, message: UUID, attempt: int, error: str) -> None:
        async with self._db.tenant(org) as conn:
            await self._close(conn, message, attempt, "failed", error)

    async def _reject(self, org: UUID, message: OutgoingMessage, attempt: int, error: PermanentError) -> None:
        async with self._db.tenant(org) as conn:
            status = "bounced" if error.bounced else "failed"
            await self._close(conn, message.id, attempt, status, str(error))
            if error.suppress:
                await suppress(conn, message.channel, message.recipient, error.suppress)

    @staticmethod
    async def _close(conn: Conn, message: UUID, attempt: int, status: str, error: str) -> None:
        await conn.execute(
            "UPDATE campaign_messages SET status = %s, last_error = %s"
            " WHERE id = %s AND status = 'sending' AND attempts = %s",
            (status, error[:500], message, attempt),
        )

    async def _retry_or_fail(
        self, org: UUID, message: UUID, attempt: int, error: str, retry_after: float | None
    ) -> None:
        if attempt >= MAX_ATTEMPTS:
            await self._fail(org, message, attempt, f"gave up after {attempt} attempts: {error}")
            return
        delay = max(self._settings.worker_retry_base_seconds * 4 ** (attempt - 1), retry_after or 0)
        async with self._db.tenant(org) as conn:
            # The shared lock orders this against cancel(), which locks the campaign before its messages.
            campaigns = await many(
                conn,
                "SELECT status FROM campaigns WHERE id ="
                " (SELECT campaign_id FROM campaign_messages WHERE id = %s) FOR SHARE",
                (message,),
            )
            active = bool(campaigns) and campaigns[0]["status"] == "sending"
            await conn.execute(
                "UPDATE campaign_messages SET status = %s, last_error = %s, next_attempt_at = now() + %s"
                " WHERE id = %s AND status = 'sending' AND attempts = %s",
                (
                    "queued" if active else "suppressed",
                    error[:500] if active else "campaign cancelled",
                    timedelta(seconds=delay),
                    message,
                    attempt,
                ),
            )


async def _main() -> None:
    settings = load_settings()
    providers = build_providers(settings)
    async with Database(
        settings.database_url.get_secret_value(),
        max(settings.db_max_connections, settings.worker_concurrency + 1),
    ) as db:
        worker = Worker(settings, db, providers)
        loop = asyncio.get_running_loop()
        for sig in (signal.SIGTERM, signal.SIGINT):
            loop.add_signal_handler(sig, worker.stop.set)
        modes = ", ".join(f"{c}={p.name}" for c, p in providers.items())
        log.info("worker started (%s)", modes)
        try:
            await worker.run()
        finally:
            await close_providers(providers)
        log.info("worker stopped")


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s %(message)s")
    logging.getLogger("httpx").setLevel(logging.WARNING)  # it logs full URLs
    try:
        asyncio.run(_main())
    except (RuntimeError, ValueError, psycopg.Error, TimeoutError) as e:
        raise SystemExit(f"worker cannot start: {e}") from None


if __name__ == "__main__":
    main()
