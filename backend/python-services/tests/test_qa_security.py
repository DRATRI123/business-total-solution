"""QA: what the marketing API does with hostile input and with tokens of the real Rust server."""

import asyncio
import hashlib
import hmac
import json
import os
import socket
import subprocess
import time
from collections.abc import AsyncIterator
from pathlib import Path

import httpx
import pytest

from businessos_services import tokens
from businessos_services.ids import uuid7
from businessos_services.providers.base import OutgoingMessage
from businessos_services.providers.smtp import SmtpProvider

from .conftest import MakeClient, MakeSettings
from .factory import JWT_SECRET, Org

ROOT = Path(__file__).parents[3]
HOSTILE = [
    "'; DROP TABLE parties; --",
    "' OR '1'='1",
    "%s",
    "%(q)s",
    "{}",
    "\\",
    "%",
    "_",
    "\u0000",
    "\U0001f600",
    "x" * 5000,
]


def _server() -> Path | None:
    given = os.environ.get("BUSINESSOS_SERVER")
    candidates = (
        [Path(given)] if given else [ROOT / f"target/{p}/businessos-server" for p in ("debug", "release")]
    )
    return next((p for p in candidates if p.exists()), None)


@pytest.fixture
async def rust(database_url: str) -> AsyncIterator[httpx.AsyncClient]:
    """The real server process on the same database and secret."""
    binary = _server()
    if binary is None:
        pytest.skip("build businessos-server first, or set BUSINESSOS_SERVER")
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    env = {
        "DATABASE_URL": database_url,
        "JWT_SECRET": JWT_SECRET,
        "BIND_ADDR": f"127.0.0.1:{port}",
        "ALLOW_SIGNUP": "true",
    }
    process = subprocess.Popen(  # noqa: ASYNC220
        [binary, "serve"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    try:
        async with httpx.AsyncClient(base_url=f"http://127.0.0.1:{port}/api/v1", trust_env=False) as client:
            for _ in range(100):
                try:
                    await client.get("/auth/me")
                    break
                except httpx.TransportError:
                    await asyncio.sleep(0.1)
            yield client
    finally:
        process.terminate()
        process.wait(10)


async def test_tokens_of_the_rust_server_are_accepted(
    rust: httpx.AsyncClient, client: httpx.AsyncClient
) -> None:
    signup = {
        "organization_name": "Real",
        "state_code": "24",
        "full_name": "Owner",
        "email": f"o{time.time_ns()}@example.com",
        "password": "correct horse battery",
    }
    session = (await rust.post("/auth/register", json=signup)).json()
    auth = {"Authorization": f"Bearer {session['access_token']}"}
    customer = {
        "name": "Asha",
        "customer_type": "doctor",
        "state_code": "24",
        "credit_days": 0,
        "email": "asha@example.com",
        "email_opt_in": True,
        "sms_opt_in": False,
        "whatsapp_opt_in": False,
    }
    assert (await rust.post("/customers", json=customer, headers=auth)).status_code == 201
    seen = await client.post("/segments/preview", json={"rules": {"all": []}}, headers=auth)
    assert (seen.status_code, seen.json()["total"]) == (200, 1), seen.text

    # Every default role gets here exactly what its permissions say.
    roles = (await rust.get("/roles", headers=auth)).json()
    for role in roles:
        email = f"r{time.time_ns()}@example.com"
        user = {"email": email, "full_name": "U", "password": signup["password"], "role_id": role["id"]}
        made = (await rust.post("/users", json=user, headers=auth)).json()
        login = await rust.post("/auth/login", json={"email": email, "password": signup["password"]})
        theirs = {"Authorization": f"Bearer {login.json()['access_token']}"}
        may = {"*", "marketing.read"} & set(role["permissions"])
        assert (await client.get("/segments", headers=theirs)).status_code == (200 if may else 403), role[
            "name"
        ]
        # Switched off there means switched off here, at once.
        off = {"full_name": "U", "role_id": role["id"], "is_active": False}
        assert (await rust.put(f"/users/{made['id']}", json=off, headers=auth)).status_code == 200
        assert (await client.get("/segments", headers=theirs)).status_code == 401


async def test_hostile_values_are_data(client: httpx.AsyncClient, org: Org) -> None:
    await org.customer("Asha")
    for path in (
        "/segments",
        "/campaigns",
        "/suppressions",
        "/insights/customers",
        "/insights/repeat-purchase",
    ):
        for q in HOSTILE:
            r = await client.get(path, params={"q": q}, headers=org.auth)
            assert r.status_code in (200, 422), f"{path} {q!r}: {r.text}"
    for field in (
        "customer_type",
        "state_code",
        "territory_id",
        "order_count",
        "total_spent",
        "bought_variant_id",
    ):
        for op in ("eq", "ne", "in", "gte", "lte"):
            for value in [*HOSTILE, "NaN", "Infinity", "1e400", -1, 10**30, [], ["a"] * 101]:
                rules = {"all": [{"field": field, "op": op, "value": value}]}
                body = json.dumps({"rules": rules}).encode()
                headers = {**org.auth, "Content-Type": "application/json"}
                r = await client.post("/segments/preview", content=body, headers=headers)
                assert r.status_code in (200, 422), f"{field} {op} {value!r}: {r.text}"
    for field in ("rules", "party", "p.name", "customer_type; --"):
        rules = {"all": [{"field": field, "op": "eq", "value": "x"}]}
        assert (
            await client.post("/segments/preview", json={"rules": rules}, headers=org.auth)
        ).status_code == 422
    assert len(await org.rows("SELECT id FROM parties WHERE name = 'Asha'")) == 1


def test_customer_data_cannot_break_out_of_an_email(make_settings: MakeSettings) -> None:
    settings = make_settings(smtp_host="localhost", smtp_from="shop@shop.example", smtp_security="none")
    evil = '<script>alert(1)</script>"><img src=x onerror=y>\r\nBcc: all@example.com'
    message = OutgoingMessage(
        id=uuid7(),
        channel="email",
        recipient="a@example.com",
        text=evil,
        subject=evil,
        business_name=evil,
        business_address=evil,
        reply_to="x@example.com\r\nBcc: all@example.com",
        reference="r",
        unsubscribe_url='https://shop.example/u/"><script>',
    )
    mail = SmtpProvider(settings).build(message)
    assert mail["Bcc"] is None
    assert mail["Reply-To"] is None
    raw = mail.as_bytes().partition(b"\r\n\r\n")[0]
    assert not any(line.lower().startswith(b"bcc") for line in raw.split(b"\r\n"))
    page = mail.get_body(("html",))
    assert page is not None
    text = page.get_content()
    assert "<script" not in text
    assert "<img" not in text


async def test_unsubscribe_tokens_cannot_be_forged_or_altered(client: httpx.AsyncClient, org: Org) -> None:
    secret = JWT_SECRET
    ref = tokens.MessageRef(org.id, org.user)
    good = tokens.sign(secret, "unsubscribe", ref)
    for n in range(0, len(good), 7):
        changed = good[:n] + ("A" if good[n] != "A" else "B") + good[n + 1 :]
        assert tokens.verify(secret, "unsubscribe", changed) is None, n
    for token in (
        tokens.sign("x" * 32, "unsubscribe", ref),
        tokens.sign(secret, "callback", ref),
        "A" * 64,
        "..%2f",
    ):
        assert (await client.post(f"/unsubscribe/{token}")).status_code == 404
    assert await org.rows("SELECT id FROM suppressions") == []


async def test_webhook_replays_and_floods(
    make_client: MakeClient, make_settings: MakeSettings, org: Org
) -> None:
    secret = "webhook-secret-webhook-secret"
    client = make_client(make_settings(email_webhook_secret=secret))

    def signed(raw: bytes, at: float) -> dict[str, str]:
        stamp = str(int(at))
        mac = hmac.new(secret.encode(), stamp.encode() + b"." + raw, hashlib.sha256).hexdigest()
        return {"X-Timestamp": stamp, "X-Signature": f"sha256={mac}"}

    raw = b'{"events": []}'
    for at, status in ((time.time(), 200), (time.time() - 301, 401), (time.time() + 310, 401)):
        assert (
            await client.post("/webhooks/email", content=raw, headers=signed(raw, at))
        ).status_code == status
    headers = signed(raw, time.time())
    changed = raw.replace(b"[]", b"[ ]")
    assert (await client.post("/webhooks/email", content=changed, headers=headers)).status_code == 401
    assert (await client.post("/webhooks/sms", content=raw, headers=headers)).status_code == 404
    big = b" " * 1_000_001
    assert (
        await client.post("/webhooks/email", content=big, headers=signed(big, time.time()))
    ).status_code == 413
    for damaged in (b"", b"[]", b"null", b'{"events": [{"event": "x"}]}', b"\xff", b"[" * 100_000):
        r = await client.post("/webhooks/email", content=damaged, headers=signed(damaged, time.time()))
        assert r.status_code == 422, damaged[:30]
