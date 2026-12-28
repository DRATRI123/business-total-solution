import asyncio
import contextlib
import os
import signal
import sys
import time
from collections import Counter
from collections.abc import AsyncIterator
from typing import Any
from uuid import UUID

import httpx
import pytest

from businessos_services.config import Settings
from businessos_services.contacts import Channel
from businessos_services.db import Database
from businessos_services.providers.base import PermanentError, TransientError, UnknownOutcomeError
from businessos_services.providers.registry import build_providers
from businessos_services.worker import MAX_ATTEMPTS, OUTCOME_UNKNOWN, Claim, Worker

from .conftest import MakeClient, MakeSettings
from .factory import JWT_SECRET, FakeProvider, Inbox, Org


def make_worker(settings: Settings, db: Database, *fakes: FakeProvider) -> Worker:
    providers = build_providers(settings)
    for fake in fakes:
        providers[fake.channel] = fake
    return Worker(settings, db, providers)


async def test_sends_to_consenting_customers_once(settings: Settings, db: Database, org: Org) -> None:
    good = await org.customer("Asha <b>", email="Shared@Example.com ")
    await org.customer("Same address", email="shared@example.com")
    await org.customer("No opt-in", email_opt_in=False)
    await org.customer("Bad address", email="nope")
    await org.customer("No address", email=None)
    await org.customer("Pending", status="pending")
    await org.customer("Blocked", status="blocked")
    await org.customer("Suppressed", email="gone@example.com")
    await org.run(
        "INSERT INTO suppressions (id, organization_id, channel, address, reason)"
        " VALUES (gen_random_uuid(), %s, 'email', 'gone@example.com', 'unsubscribed')",
        (org.id,),
    )
    campaign = await org.campaign()
    fake = FakeProvider()
    worker = make_worker(settings, db, fake)
    await worker.tick()
    await worker.tick()
    [sent] = fake.sent
    assert sent.recipient == "shared@example.com"
    assert sent.subject == "Hello Asha <b>"
    assert sent.text == "Dear Asha <b>, offers from Acme Pharma."
    assert sent.unsubscribe_url is not None
    assert sent.unsubscribe_url.startswith("https://shop.example/api/marketing/v1/unsubscribe/")
    [row] = await org.messages(campaign)
    assert (row["party_id"], row["status"], row["sandbox"], row["attempts"]) == (good, "sent", False, 1)
    assert row["provider_message_id"] == f"id-{row['id']}"
    assert row["sent_at"] is not None
    assert await org.campaign_status(campaign) == "completed"


async def test_future_campaign_waits(settings: Settings, db: Database, org: Org) -> None:
    await org.customer()
    campaign = await org.campaign()
    await org.run("UPDATE campaigns SET scheduled_at = now() + interval '1 hour' WHERE id = %s", (campaign,))
    await make_worker(settings, db).tick()
    assert await org.campaign_status(campaign) == "scheduled"
    assert await org.messages(campaign) == []


async def test_materialising_twice_adds_nobody_twice(settings: Settings, db: Database, org: Org) -> None:
    await org.customer("A")
    await org.customer("B")
    campaign = await org.campaign()
    workers = [make_worker(settings, db) for _ in range(5)]
    started = await asyncio.gather(*(w.start_due_campaign(org.id) for w in workers))
    assert started.count(True) == 1
    before = {m["id"] for m in await org.messages(campaign)}
    await org.run("UPDATE campaigns SET status = 'scheduled' WHERE id = %s", (campaign,))
    assert await workers[0].start_due_campaign(org.id)
    assert {m["id"] for m in await org.messages(campaign)} == before
    assert len(before) == 2


@pytest.mark.parametrize(
    ("change", "reason"),
    [
        ("UPDATE parties SET email_opt_in = false WHERE id = %(id)s", "customer has not opted in"),
        ("UPDATE parties SET status = 'blocked' WHERE id = %(id)s", "customer is not approved"),
        ("UPDATE parties SET email = 'new@example.com' WHERE id = %(id)s", "customer address changed"),
        (
            "INSERT INTO suppressions (id, organization_id, channel, address, reason)"
            " SELECT gen_random_uuid(), organization_id, 'email', email, 'unsubscribed' FROM parties"
            " WHERE id = %(id)s",
            "address is on the suppression list",
        ),
    ],
)
async def test_consent_is_checked_again_at_send_time(
    settings: Settings, db: Database, org: Org, change: str, reason: str
) -> None:
    party = await org.customer()
    campaign = await org.campaign()
    fake = FakeProvider()
    worker = make_worker(settings, db, fake)
    await worker.start_due_campaign(org.id)
    await org.run(change, {"id": party})
    await worker.tick()
    assert fake.sent == []
    [row] = await org.messages(campaign)
    assert (row["status"], row["last_error"], row["attempts"]) == ("suppressed", reason, 0)
    assert await org.campaign_status(campaign) == "completed"


async def test_suppression_is_per_channel(settings: Settings, db: Database, org: Org) -> None:
    await org.customer(phone="9876543210")
    await org.run(
        "INSERT INTO suppressions (id, organization_id, channel, address, reason)"
        " VALUES (gen_random_uuid(), %s, 'whatsapp', '+919876543210', 'unsubscribed')",
        (org.id,),
    )
    sms, whatsapp = FakeProvider("sms"), FakeProvider("whatsapp")
    by_sms, by_whatsapp = await org.campaign("sms"), await org.campaign("whatsapp")
    await make_worker(settings, db, sms, whatsapp).tick()
    assert [m.recipient for m in sms.sent] == ["+919876543210"]
    assert whatsapp.sent == []
    assert await org.campaign_status(by_sms) == "completed"
    assert await org.campaign_status(by_whatsapp) == "failed"
    [row] = await org.rows("SELECT failure_reason FROM campaigns WHERE id = %s", (by_whatsapp,))
    assert row["failure_reason"] == "no reachable customer in the segment"


async def test_concurrent_workers_send_each_message_once(
    database_url: str, make_settings: MakeSettings, org: Org
) -> None:
    for i in range(60):
        await org.customer(f"C{i}")
    campaign = await org.campaign()
    settings = make_settings(worker_concurrency=5)
    fake = FakeProvider()

    async def worker_with_its_own_pool() -> None:
        async with Database(database_url, 6) as own:
            worker = make_worker(settings, own, fake)
            while await org.campaign_status(campaign) != "completed":
                await worker.tick()

    await asyncio.wait_for(asyncio.gather(*(worker_with_its_own_pool() for _ in range(4))), 60)
    assert len(fake.sent) == 60
    assert set(Counter(m.recipient for m in fake.sent).values()) == {1}
    assert {(m["status"], m["attempts"]) for m in await org.messages(campaign)} == {("sent", 1)}


async def test_transient_errors_are_retried_with_backoff(
    make_settings: MakeSettings, db: Database, org: Org
) -> None:
    await org.customer()
    campaign = await org.campaign()
    fake = FakeProvider("email", TransientError("busy"))
    worker = make_worker(make_settings(worker_retry_base_seconds=30), db, fake)
    await worker.tick()
    await worker.tick()
    assert len(fake.sent) == 1  # not due yet
    query = "SELECT status, attempts, last_error, next_attempt_at - now() AS wait FROM campaign_messages"
    [row] = await org.rows(query)
    assert (row["status"], row["attempts"], row["last_error"]) == ("queued", 1, "busy")
    assert 25 < row["wait"].total_seconds() <= 30
    await org.run("UPDATE campaign_messages SET next_attempt_at = now()")
    fake.script = [TransientError("busy again", retry_after=2000)]
    await worker.tick()
    [row] = await org.rows(query)
    assert row["wait"].total_seconds() > 1900  # the provider's wish beats our shorter backoff
    await org.run("UPDATE campaign_messages SET next_attempt_at = now()")
    await worker.tick()
    assert len(fake.sent) == 2  # and the whole channel is paused
    fresh = make_worker(make_settings(), db, fake)
    await fresh.tick()
    [message] = await org.messages(campaign)
    assert (message["status"], message["attempts"], message["last_error"]) == ("sent", 3, None)


async def test_gives_up_after_five_attempts(settings: Settings, db: Database, org: Org) -> None:
    await org.customer()
    campaign = await org.campaign()
    fake = FakeProvider("email", *[TransientError("down")] * 10)
    worker = make_worker(settings, db, fake)
    for _ in range(8):
        await worker.tick()
    assert len(fake.sent) == MAX_ATTEMPTS == 5
    [row] = await org.messages(campaign)
    assert (row["status"], row["attempts"]) == ("failed", 5)
    assert row["last_error"] == "gave up after 5 attempts: down"
    assert await org.campaign_status(campaign) == "failed"


@pytest.mark.parametrize(
    ("error", "status", "suppressed"),
    [
        (PermanentError("bad content"), "failed", None),
        (PermanentError("no such user", bounced=True, suppress="bounced"), "bounced", "bounced"),
        (PermanentError("opted out", suppress="unsubscribed"), "failed", "unsubscribed"),
        (UnknownOutcomeError("cut off"), "failed", None),
        (KeyError("bug"), "failed", None),
    ],
)
async def test_final_errors_are_not_retried(
    settings: Settings, db: Database, org: Org, error: Exception, status: str, suppressed: str | None
) -> None:
    await org.customer(email="a@example.com")
    campaign = await org.campaign()
    fake = FakeProvider("email", error)
    worker = make_worker(settings, db, fake)
    for _ in range(3):
        await worker.tick()
    assert len(fake.sent) == 1
    [row] = await org.messages(campaign)
    assert row["status"] == status
    assert (await org.suppressed()).get(("email", "a@example.com")) == suppressed


async def test_crash_between_claim_and_result(make_settings: MakeSettings, db: Database, org: Org) -> None:
    await org.customer()
    campaign = await org.campaign()
    fake = FakeProvider()
    worker = make_worker(
        make_settings(provider_timeout_seconds=0.01, worker_stuck_after_seconds=0.5), db, fake
    )
    await worker.start_due_campaign(org.id)
    claim = await worker.claim(org.id, "email")
    assert isinstance(claim, Claim)
    # the claim is visible to others before any provider call
    assert [m["status"] for m in await org.messages(campaign)] == ["sending"]
    await worker.tick()
    assert await org.campaign_status(campaign) == "sending"  # maybe still in progress elsewhere
    await asyncio.sleep(0.6)
    await worker.tick()
    assert fake.sent == []
    [row] = await org.messages(campaign)
    assert (row["status"], row["last_error"]) == ("failed", OUTCOME_UNKNOWN)
    # the worker was only slow: its late result replaces the assumption
    await worker._sent(org.id, claim.message.id, claim.attempt, "late", False)
    [row] = await org.messages(campaign)
    assert (row["status"], row["provider_message_id"], row["last_error"]) == ("sent", "late", None)


async def test_cancellation(settings: Settings, db: Database, org: Org, make_client: MakeClient) -> None:
    for i in range(5):
        await org.customer(f"C{i}")
    campaign = await org.campaign()
    client = make_client(settings)

    class CancelsDuringSecondSend(FakeProvider):
        async def send(self, message: Any) -> str | None:
            if len(self.sent) == 1:
                r = await client.post(f"/campaigns/{campaign}/cancel", headers=org.auth)
                assert r.json()["status"] == "cancelled"
                self.script = [TransientError("busy")]
            return await super().send(message)

    fake = CancelsDuringSecondSend()
    worker = make_worker(settings.model_copy(update={"worker_concurrency": 1}), db, fake)
    for _ in range(3):
        await worker.tick()
    assert len(fake.sent) == 2
    rows = await org.messages(campaign)
    assert Counter(r["status"] for r in rows) == {"sent": 1, "suppressed": 4}
    assert {r["last_error"] for r in rows if r["status"] == "suppressed"} == {"campaign cancelled"}
    assert await org.campaign_status(campaign) == "cancelled"
    stats = (await client.get(f"/campaigns/{campaign}", headers=org.auth)).json()["stats"]
    assert (stats["total"], stats["sent"], stats["suppressed"], stats["queued"]) == (5, 1, 4, 0)


async def test_cancel_before_start(
    settings: Settings, db: Database, org: Org, make_client: MakeClient
) -> None:
    await org.customer()
    campaign = await org.campaign()
    await make_client(settings).post(f"/campaigns/{campaign}/cancel", headers=org.auth)
    await make_worker(settings, db).tick()
    assert await org.messages(campaign) == []


@pytest.mark.parametrize("channel", ["email", "sms", "whatsapp"])
async def test_sandbox_never_claims_a_delivery(
    settings: Settings, db: Database, org: Org, make_client: MakeClient, channel: Channel
) -> None:
    await org.customer()
    campaign = await org.campaign(channel)
    await make_worker(settings, db).tick()
    [row] = await org.messages(campaign)
    assert (row["status"], row["sandbox"], row["sent_at"], row["provider_message_id"]) == (
        "sent",
        True,
        None,
        None,
    )
    client = make_client(settings)
    shown = (await client.get(f"/campaigns/{campaign}", headers=org.auth)).json()
    assert (shown["status"], shown["sandbox"]) == ("completed", True)
    assert shown["stats"] == {
        "total": 1,
        "queued": 0,
        "sent": 0,
        "delivered": 0,
        "opened": 0,
        "clicked": 0,
        "bounced": 0,
        "failed": 0,
        "suppressed": 0,
        "simulated": 1,
    }
    page = (await client.get(f"/campaigns/{campaign}/messages?status=sent", headers=org.auth)).json()
    assert page["items"][0]["sandbox"] is True


async def test_invalid_stored_rules_fail_the_campaign(settings: Settings, db: Database, org: Org) -> None:
    campaign = await org.campaign(rules='{"all": [{"field": "1=1", "op": "eq", "value": "x"}]}')
    await make_worker(settings, db).tick()
    assert await org.campaign_status(campaign) == "failed"


async def test_organizations_do_not_mix(settings: Settings, db: Database, org: Org, other_org: Org) -> None:
    await org.customer(email="one@example.com")
    await other_org.customer(email="two@example.com")
    first, second = await org.campaign(body="first"), await other_org.campaign(body="second")
    fake = FakeProvider()
    await make_worker(settings, db, fake).tick()
    assert {(m.text, m.recipient) for m in fake.sent} == {
        ("first", "one@example.com"),
        ("second", "two@example.com"),
    }
    assert len(await org.messages(first)) == len(await other_org.messages(second)) == 1


async def test_throttle(make_settings: MakeSettings, db: Database, org: Org) -> None:
    for i in range(4):
        await org.customer(f"C{i}")
    await org.campaign()
    fake = FakeProvider()
    begin = time.monotonic()
    await make_worker(make_settings(email_rate_per_second=10), db, fake).tick()
    assert len(fake.sent) == 4
    assert time.monotonic() - begin >= 0.3


# ---------------------------------------------------------------- real processes and a real SMTP server


@contextlib.asynccontextmanager
async def process(module: str, **env: str) -> AsyncIterator[asyncio.subprocess.Process]:
    base = {k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "LANG")}
    child = await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        module,
        env={**base, **env},
        stdout=asyncio.subprocess.DEVNULL,
        stderr=asyncio.subprocess.PIPE,
    )
    try:
        yield child
    finally:
        if child.returncode is None:
            child.kill()
        await child.wait()


def worker_env(database_url: str, port: int, **more: str) -> dict[str, str]:
    return {
        "DATABASE_URL": database_url,
        "JWT_SECRET": JWT_SECRET,
        "MARKETING_PUBLIC_URL": "https://shop.example",
        "SMTP_HOST": "127.0.0.1",
        "SMTP_PORT": str(port),
        "SMTP_SECURITY": "none",
        "SMTP_FROM": "news@acme.example",
        "EMAIL_RATE_PER_SECOND": "1000",
        "WORKER_POLL_SECONDS": "0.1",
        "WORKER_CONCURRENCY": "1",
        **more,
    }


async def until(check: Any, timeout: float = 20) -> None:
    async with asyncio.timeout(timeout):
        while not await check():
            await asyncio.sleep(0.05)


async def test_killed_worker_process_does_not_cause_a_second_send(
    database_url: str, org: Org, smtp: tuple[Inbox, int]
) -> None:
    inbox, port = smtp
    first, second = await org.customer("First"), await org.customer("Second")
    campaign = await org.campaign()
    inbox.delay = 5

    async def has_mail() -> bool:
        return len(inbox.recipients) == 1

    async def done() -> bool:
        return await org.campaign_status(campaign) == "completed"

    async with process("businessos_services.worker", **worker_env(database_url, port)) as child:
        await until(has_mail)
        child.send_signal(signal.SIGKILL)
        await child.wait()
    inbox.delay = 0
    quick = {"PROVIDER_TIMEOUT_SECONDS": "2", "WORKER_STUCK_AFTER_SECONDS": "6"}
    async with process("businessos_services.worker", **worker_env(database_url, port, **quick)):
        await until(done)
    assert len(inbox.recipients) == len(set(inbox.recipients)) == 2
    status: dict[UUID, tuple[str, str | None]] = {
        m["party_id"]: (m["status"], m["last_error"]) for m in await org.messages(campaign)
    }
    assert sorted(status.values(), key=str) == [("failed", OUTCOME_UNKNOWN), ("sent", None)]
    assert set(status) == {first, second}


async def test_sigterm_finishes_the_message_in_hand(
    database_url: str, org: Org, smtp: tuple[Inbox, int]
) -> None:
    inbox, port = smtp
    for i in range(3):
        await org.customer(f"C{i}")
    campaign = await org.campaign()
    inbox.delay = 1

    async def has_mail() -> bool:
        return len(inbox.recipients) == 1

    async with process("businessos_services.worker", **worker_env(database_url, port)) as child:
        await until(has_mail)
        child.send_signal(signal.SIGTERM)
        assert await asyncio.wait_for(child.wait(), 10) == 0
    assert Counter(m["status"] for m in await org.messages(campaign)) == {"sent": 1, "queued": 2}


@pytest.mark.parametrize("module", ["businessos_services.worker", "businessos_services.api.app"])
@pytest.mark.parametrize(
    ("env", "problem"),
    [
        ({}, "JWT_SECRET"),
        ({"JWT_SECRET": "too-short"}, "at least 32 characters"),
        ({"JWT_SECRET": JWT_SECRET, "SMTP_HOST": "smtp.example.com"}, "SMTP_FROM"),
    ],
)
async def test_refuses_to_start(database_url: str, module: str, env: dict[str, str], problem: str) -> None:
    async with process(module, DATABASE_URL=database_url, **env) as child:
        _, stderr = await asyncio.wait_for(child.communicate(), 20)
        assert child.returncode == 1
        text = stderr.decode()
        assert problem in text
        assert "too-short" not in text
        assert "Traceback" not in text


async def test_api_process_serves_and_stops(database_url: str, unused_tcp_port: int) -> None:
    env = {"DATABASE_URL": database_url, "JWT_SECRET": JWT_SECRET}
    bind = f"127.0.0.1:{unused_tcp_port}"
    async with (
        process("businessos_services.api.app", MARKETING_BIND_ADDR=bind, **env) as child,
        httpx.AsyncClient(trust_env=False) as http,
    ):

        async def healthy() -> bool:
            with contextlib.suppress(httpx.ConnectError):
                return (await http.get(f"http://{bind}/health")).status_code == 204
            return False

        await until(healthy)
        child.send_signal(signal.SIGTERM)
        assert (
            await asyncio.wait_for(child.wait(), 10) == -signal.SIGTERM
        )  # uvicorn passes the signal on after its clean stop
