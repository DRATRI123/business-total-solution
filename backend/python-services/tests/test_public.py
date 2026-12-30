import hashlib
import hmac
import json
import time
from typing import Any
from uuid import UUID, uuid4

import httpx
import pytest

from businessos_services import tokens
from businessos_services.config import Settings
from businessos_services.contacts import Channel
from businessos_services.db import Database
from businessos_services.providers.registry import build_providers
from businessos_services.worker import Worker

from .conftest import MakeClient, MakeSettings
from .factory import JWT_SECRET, FakeProvider, Org

HOOK = "hook-secret-hook-secret"
APP = "meta-app-secret-0123"
VERIFY = "meta-verify-token-0123"
PHONE_ID = "1055"


@pytest.fixture
def settings(make_settings: MakeSettings) -> Settings:
    return make_settings(
        email_webhook_secret=HOOK,
        sms_webhook_secret=HOOK,
        whatsapp_app_secret=APP,
        whatsapp_verify_token=VERIFY,
        whatsapp_access_token="t",
        whatsapp_phone_number_id=PHONE_ID,
    )


async def sent_message(settings: Settings, db: Database, org: Org, channel: Channel, **customer: Any) -> UUID:
    await org.customer(**customer)
    campaign = await org.campaign(channel)
    await Worker(settings, db, {**build_providers(settings), channel: FakeProvider(channel)}).tick()
    [row] = await org.messages(campaign)
    assert row["status"] == "sent"
    message: UUID = row["id"]
    return message


async def status_of(org: Org, message: UUID) -> str:
    [row] = await org.rows("SELECT status FROM campaign_messages WHERE id = %s", (message,))
    return str(row["status"])


def reference(org: Org, message: UUID, purpose: tokens.Purpose = "callback", secret: str = JWT_SECRET) -> str:
    return tokens.sign(secret, purpose, tokens.MessageRef(org.id, message))


async def post_event(
    client: httpx.AsyncClient, *events: dict[str, Any], provider: str = "email", at: float | None = None
) -> httpx.Response:
    raw = json.dumps({"events": events}).encode()
    stamp = str(int(at if at is not None else time.time()))
    signature = hmac.new(HOOK.encode(), stamp.encode() + b"." + raw, hashlib.sha256).hexdigest()
    return await client.post(
        f"/webhooks/{provider}",
        content=raw,
        headers={"X-Timestamp": stamp, "X-Signature": f"sha256={signature}"},
    )


async def post_meta(
    client: httpx.AsyncClient, value: dict[str, Any], *, secret: str = APP, phone_id: str = PHONE_ID
) -> httpx.Response:
    change = {"value": {"metadata": {"phone_number_id": phone_id}, **value}}
    raw = json.dumps({"object": "whatsapp_business_account", "entry": [{"changes": [change]}]}).encode()
    signature = hmac.new(secret.encode(), raw, hashlib.sha256).hexdigest()
    return await client.post(
        "/webhooks/whatsapp", content=raw, headers={"X-Hub-Signature-256": f"sha256={signature}"}
    )


# ---------------------------------------------------------------- unsubscribe


async def test_unsubscribe(client: httpx.AsyncClient, settings: Settings, db: Database, org: Org) -> None:
    message = await sent_message(settings, db, org, "email", email="asha@example.com")
    path = f"/unsubscribe/{reference(org, message, 'unsubscribe')}"
    page = await client.get(path)
    assert page.status_code == 200
    assert '<form method="post">' in page.text
    assert "asha@example.com" not in page.text
    assert page.headers["cache-control"] == "no-store"
    assert "default-src 'none'" in page.headers["content-security-policy"]
    assert await org.suppressed() == {}  # opening the link changes nothing
    for _ in range(2):  # RFC 8058 one-click, and safe to repeat
        r = await client.post(path, content="List-Unsubscribe=One-Click")
        assert r.status_code == 200
    assert await org.suppressed() == {("email", "asha@example.com"): "unsubscribed"}


async def test_unsubscribe_rejects_other_tokens(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org, other_org: Org
) -> None:
    message = await sent_message(settings, db, org, "email")
    good = reference(org, message, "unsubscribe")
    for bad in (
        "x",
        good[:-1] + ("A" if good[-1] != "A" else "B"),
        reference(org, message, "callback"),  # visible in the Message-ID
        reference(org, message, "unsubscribe", "z" * 32),
        reference(other_org, message, "unsubscribe"),  # valid signature, message of another tenant
        reference(org, uuid4(), "unsubscribe"),
    ):
        for method in ("GET", "POST"):
            assert (await client.request(method, f"/unsubscribe/{bad}")).status_code == 404
    assert await org.suppressed() == {}
    assert await other_org.suppressed() == {}


# ---------------------------------------------------------------- generic events


async def test_event_signatures(
    client: httpx.AsyncClient, make_client: MakeClient, make_settings: MakeSettings
) -> None:
    assert (await post_event(client)).json() == {"processed": 0, "ignored": 0}
    for headers in (
        {},
        {"X-Timestamp": str(int(time.time())), "X-Signature": "sha256=" + "0" * 64},
        {"X-Timestamp": str(int(time.time())), "X-Signature": b"sha256=\xff"},
    ):
        r = await client.post("/webhooks/email", content=b'{"events":[]}', headers=headers)  # type: ignore[arg-type]
        assert r.status_code == 401
    assert (await post_event(client, at=time.time() - 400)).status_code == 401
    unconfigured = make_client(make_settings())
    assert (await post_event(unconfigured)).status_code == 404
    assert (await client.post("/webhooks/other")).status_code == 422
    assert (await post_event(client, {"event": "exploded"})).status_code == 422


async def test_status_only_moves_forward(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org
) -> None:
    message = await sent_message(settings, db, org, "email")
    ref = reference(org, message)
    for event, expected in (
        ("sent", "sent"),
        ("delivered", "delivered"),
        ("sent", "delivered"),
        ("failed", "delivered"),
        ("opened", "opened"),
        ("delivered", "opened"),
        ("clicked", "clicked"),
        ("opened", "clicked"),
        ("hard_bounce", "clicked"),
        ("soft_bounce", "clicked"),
    ):
        r = await post_event(client, {"event": event, "reference": ref})
        assert r.json() == {"processed": 1, "ignored": 0}
        assert await status_of(org, message) == expected, event
    campaign = (await client.get("/campaigns", headers=org.auth)).json()["items"][0]
    assert {k: campaign["stats"][k] for k in ("sent", "delivered", "opened", "clicked")} == {
        "sent": 1,
        "delivered": 1,
        "opened": 1,
        "clicked": 1,
    }


async def test_bounce_and_complaint_suppress(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org, other_org: Org
) -> None:
    message = await sent_message(settings, db, org, "email", email="a@example.com")
    soft = {"event": "soft_bounce", "reference": reference(org, message)}
    await post_event(client, soft)
    assert await org.suppressed() == {}
    # a mail service may echo only our Message-ID; an address in the event is never trusted
    message_id = f"<{reference(org, message)}@acme.example>"
    await post_event(client, {"event": "hard_bounce", "message_id": message_id, "address": "b@example.com"})
    assert await status_of(org, message) == "bounced"
    assert await org.suppressed() == {("email", "a@example.com"): "bounced"}
    await post_event(client, {"event": "delivered", "message_id": message_id})
    assert await status_of(org, message) == "bounced"
    await post_event(client, {"event": "complaint", "message_id": message_id})
    assert await org.suppressed() == {("email", "a@example.com"): "complaint"}
    assert await other_org.suppressed() == {}


async def test_events_by_provider_id_and_channel(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org, other_org: Org
) -> None:
    message = await sent_message(settings, db, org, "sms")
    known = {"event": "delivered", "message_id": f"id-{message}"}
    assert (await post_event(client, known, provider="email")).json()["ignored"] == 1  # other channel
    forged = {"event": "delivered", "reference": reference(other_org, message)}
    assert (await post_event(client, forged, provider="sms")).json()["ignored"] == 1
    assert (await post_event(client, {"event": "delivered"}, provider="sms")).json()["ignored"] == 1
    assert await status_of(org, message) == "sent"
    assert (await post_event(client, known, provider="sms")).json()["processed"] == 1
    assert await status_of(org, message) == "delivered"


async def test_ambiguous_provider_id_is_ignored(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org, other_org: Org
) -> None:
    for tenant in (org, other_org):
        await sent_message(settings, db, tenant, "sms")
        await tenant.run("UPDATE campaign_messages SET provider_message_id = 'same'")
    r = await post_event(client, {"event": "unsubscribed", "message_id": "same"}, provider="sms")
    assert r.json() == {"processed": 0, "ignored": 1}
    assert await org.suppressed() == await other_org.suppressed() == {}


async def test_event_corrects_an_unknown_outcome(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org
) -> None:
    message = await sent_message(settings, db, org, "email")
    await org.run("UPDATE campaign_messages SET status = 'failed', sent_at = NULL, last_error = 'x'")
    await post_event(client, {"event": "delivered", "reference": reference(org, message)})
    [row] = await org.rows("SELECT status, last_error, sent_at IS NOT NULL AS sent FROM campaign_messages")
    assert row == {"status": "delivered", "last_error": None, "sent": True}


async def test_sandbox_messages_ignore_events(
    client: httpx.AsyncClient, make_settings: MakeSettings, db: Database, org: Org
) -> None:
    await org.customer()
    campaign = await org.campaign()
    sandboxed = make_settings()
    await Worker(sandboxed, db, build_providers(sandboxed)).tick()
    [row] = await org.messages(campaign)
    r = await post_event(client, {"event": "delivered", "reference": reference(org, row["id"])})
    assert r.json()["ignored"] == 1
    assert await status_of(org, row["id"]) == "sent"


# ---------------------------------------------------------------- WhatsApp


async def test_whatsapp_handshake(client: httpx.AsyncClient) -> None:
    query = {"hub.mode": "subscribe", "hub.verify_token": VERIFY, "hub.challenge": "1158201444"}
    r = await client.get("/webhooks/whatsapp", params=query)
    assert (r.status_code, r.text) == (200, "1158201444")
    assert r.headers["content-type"].startswith("text/plain")
    for wrong in ({"hub.verify_token": "é"}, {"hub.verify_token": ""}, {"hub.mode": "x"}):
        assert (await client.get("/webhooks/whatsapp", params={**query, **wrong})).status_code == 403


async def test_whatsapp_statuses(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org
) -> None:
    message = await sent_message(settings, db, org, "whatsapp")
    by_reference = {
        "id": "wamid.1",
        "status": "delivered",
        "biz_opaque_callback_data": reference(org, message),
    }
    forged = await post_meta(client, {"statuses": [by_reference]}, secret="wrong")
    assert forged.status_code == 401
    other_number = await post_meta(client, {"statuses": [by_reference]}, phone_id="999")
    assert other_number.json() == {"processed": 0, "ignored": 0}
    assert await status_of(org, message) == "sent"
    await post_meta(client, {"statuses": [by_reference]})
    assert await status_of(org, message) == "delivered"
    await post_meta(client, {"statuses": [{"id": f"id-{message}", "status": "read"}]})
    assert await status_of(org, message) == "opened"
    assert (await post_meta(client, {"statuses": "junk", "messages": [1, {"from": 5}]})).status_code == 200


async def test_whatsapp_failure_after_opt_out(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org
) -> None:
    message = await sent_message(settings, db, org, "whatsapp", phone="9876543210")
    errors = [{"code": 131050, "title": "User has stopped marketing messages"}]
    await post_meta(client, {"statuses": [{"id": f"id-{message}", "status": "failed", "errors": errors}]})
    assert await status_of(org, message) == "failed"
    assert await org.suppressed() == {("whatsapp", "+919876543210"): "unsubscribed"}


@pytest.mark.parametrize("way", ["reply", "plain", "button", "preference"])
async def test_whatsapp_stop(
    client: httpx.AsyncClient, settings: Settings, db: Database, org: Org, other_org: Org, way: str
) -> None:
    phone = f"9{uuid4().int % 10**9:09d}"
    first = await sent_message(settings, db, org, "whatsapp", phone=phone)
    await sent_message(settings, db, other_org, "whatsapp", phone=phone)  # the more recent sender
    sender = f"91{phone}"
    chat = await post_meta(client, {"messages": [{"from": sender, "text": {"body": "please don't stop"}}]})
    assert chat.json() == {"processed": 0, "ignored": 0}
    ways: dict[str, dict[str, Any]] = {
        "reply": {
            "messages": [{"from": sender, "text": {"body": " Stop. "}, "context": {"id": f"id-{first}"}}]
        },
        "plain": {"messages": [{"from": sender, "text": {"body": "STOP"}}]},
        "button": {"messages": [{"from": sender, "button": {"text": "Stop promotions"}}]},
        "preference": {"user_preferences": [{"wa_id": sender, "value": "stop"}]},
    }
    assert (await post_meta(client, ways[way])).json() == {"processed": 1, "ignored": 0}
    stopped, untouched = (org, other_org) if way == "reply" else (other_org, org)
    assert await stopped.suppressed() == {("whatsapp", f"+91{phone}"): "unsubscribed"}
    assert await untouched.suppressed() == {}


async def test_stop_from_a_stranger_changes_nothing(client: httpx.AsyncClient) -> None:
    r = await post_meta(client, {"messages": [{"from": "919000000001", "text": {"body": "stop"}}]})
    assert r.json() == {"processed": 0, "ignored": 1}
