import email
import json
import ssl
from email.message import EmailMessage
from email.policy import default
from pathlib import Path
from typing import Any
from uuid import uuid4

import httpx
import pytest
import trustme
from aiosmtpd.controller import Controller
from aiosmtpd.smtp import AuthResult

from businessos_services.config import Settings
from businessos_services.contacts import Channel
from businessos_services.providers.base import (
    OutgoingMessage,
    PermanentError,
    TransientError,
    UnknownOutcomeError,
)
from businessos_services.providers.sms import HttpSmsProvider
from businessos_services.providers.smtp import SmtpProvider
from businessos_services.providers.whatsapp import WhatsAppProvider

from .conftest import MakeSettings
from .factory import Inbox

LINK = "https://shop.example/api/marketing/v1/unsubscribe/" + "a" * 64


def message(channel: Channel = "email", **values: Any) -> OutgoingMessage:
    base: dict[str, Any] = {
        "id": uuid4(),
        "channel": channel,
        "recipient": "asha@example.com" if channel == "email" else "+919876543210",
        "subject": "Offer",
        "text": "Hello",
        "business_name": "Acme Pharma",
        "business_address": "1 MG Road",
        "unsubscribe_url": LINK,
        "reference": "r" * 64,
    }
    return OutgoingMessage(**{**base, **values})


def smtp_settings(make: MakeSettings, port: int, **values: object) -> Settings:
    base: dict[str, object] = {
        "smtp_host": "127.0.0.1",
        "smtp_port": port,
        "smtp_security": "none",
        "smtp_from": "Ignored <news@acme.example>",
        "provider_timeout_seconds": 5,
    }
    return make(**{**base, **values})


async def test_smtp_message(make_settings: MakeSettings, smtp: tuple[Inbox, int]) -> None:
    inbox, port = smtp
    provider = SmtpProvider(smtp_settings(make_settings, port))
    returned = await provider.send(
        message(
            subject="दिवाली offer\r\nBcc: victim@example.com",
            text="Hi <script>alert(1)</script>\n.\n" + "long " * 400,
            business_name="Acme\r\nX-Evil: 1",
            reply_to="office@acme.example\r\nX-Evil: 2",
        )
    )
    assert inbox.recipients == ["asha@example.com"]
    raw = inbox.mails[0]
    assert f"List-Unsubscribe: <{LINK}>\r\n".encode() in raw  # on one line, not encoded
    mail = email.message_from_bytes(raw, policy=default)
    assert isinstance(mail, EmailMessage)
    assert mail["Subject"] == "दिवाली offer Bcc: victim@example.com"
    assert mail["To"] == "asha@example.com"
    assert mail["From"].addresses[0].addr_spec == "news@acme.example"
    assert mail["From"].addresses[0].display_name == "Acme X-Evil: 1"
    assert mail["List-Unsubscribe-Post"] == "List-Unsubscribe=One-Click"
    assert mail["Message-ID"] == returned == f"<{'r' * 64}@acme.example>"
    for forged in ("Bcc", "X-Evil", "Reply-To"):
        assert mail[forged] is None
    plain, rich = mail.get_body(("plain",)), mail.get_body(("html",))
    assert plain is not None
    assert rich is not None
    text, html = plain.get_content(), rich.get_content()
    assert "\n.\nlong " in text.replace("\r\n", "\n")
    assert f"Unsubscribe: {LINK}" in text
    assert "1 MG Road" in text
    assert "&lt;script&gt;" in html
    assert "<script>" not in html
    assert f'<a href="{LINK}">Unsubscribe</a>' in html


@pytest.mark.parametrize(
    ("rcpt", "data", "error", "bounced"),
    [
        ("550 5.1.1 no such user", None, PermanentError, True),
        ("550 5.7.1 blocked by policy", None, PermanentError, False),
        ("451 4.7.1 try later", None, TransientError, False),
        (None, "554 5.7.1 spam", PermanentError, False),
        (None, "452 4.3.1 full", TransientError, False),
    ],
)
async def test_smtp_refusals(
    make_settings: MakeSettings,
    smtp: tuple[Inbox, int],
    rcpt: str | None,
    data: str | None,
    error: type[Exception],
    bounced: bool,
) -> None:
    inbox, port = smtp
    inbox.rcpt, inbox.data = rcpt, data
    with pytest.raises(error) as caught:
        await SmtpProvider(smtp_settings(make_settings, port)).send(message())
    if isinstance(caught.value, PermanentError):
        assert caught.value.bounced is bounced
        assert caught.value.suppress == ("bounced" if bounced else None)


async def test_smtp_connection_problems(
    make_settings: MakeSettings, smtp: tuple[Inbox, int], unused_tcp_port_factory: Any
) -> None:
    inbox, port = smtp
    with pytest.raises(TransientError):  # nothing was handed over: safe to retry
        await SmtpProvider(smtp_settings(make_settings, unused_tcp_port_factory())).send(message())
    inbox.delay = 3
    with pytest.raises(UnknownOutcomeError):  # handed over, no answer: never retry
        await SmtpProvider(smtp_settings(make_settings, port, provider_timeout_seconds=0.3)).send(message())
    # a server without STARTTLS never sees the password or the mail
    secure = smtp_settings(
        make_settings, port, smtp_security="starttls", smtp_username="u", smtp_password="p"
    )
    with pytest.raises(TransientError):
        await SmtpProvider(secure).send(message())
    assert len(inbox.mails) == 1
    with pytest.raises(PermanentError):
        await SmtpProvider(smtp_settings(make_settings, port)).send(message(unsubscribe_url=None))


async def test_smtp_login_over_starttls(
    make_settings: MakeSettings, unused_tcp_port: int, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    authority = trustme.CA()
    context = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
    authority.issue_cert("127.0.0.1").configure_cert(context)
    inbox = Inbox()

    def check(server: Any, session: Any, envelope: Any, mechanism: str, data: Any) -> AuthResult:
        good = (data.login, data.password) == (b"user", b"app password")
        return AuthResult(success=good, handled=False)

    controller = Controller(
        inbox,
        hostname="127.0.0.1",
        port=unused_tcp_port,
        tls_context=context,
        require_starttls=True,
        auth_required=True,
        authenticator=check,
    )
    controller.start()

    def provider(password: str) -> SmtpProvider:
        return SmtpProvider(
            smtp_settings(
                make_settings,
                unused_tcp_port,
                smtp_security="starttls",
                smtp_username="user",
                smtp_password=password,
            )
        )

    try:
        with pytest.raises(TransientError):  # unknown certificate authority
            await provider("app password").send(message())
        trusted = tmp_path / "ca.pem"
        authority.cert_pem.write_to_path(trusted)
        monkeypatch.setenv("SSL_CERT_FILE", str(trusted))
        with pytest.raises(TransientError, match="login refused"):
            await provider("wrong").send(message())
        assert inbox.mails == []
        await provider("app password").send(message())
        assert len(inbox.mails) == 1
    finally:
        controller.stop()


class Recorder:
    def __init__(
        self, status: int = 200, body: Any = None, exc: Exception | None = None, **headers: str
    ) -> None:
        self.status, self.body, self.exc, self.headers = status, body, exc, headers
        self.requests: list[httpx.Request] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        if self.exc:
            raise self.exc
        headers = {k.replace("_", "-"): v for k, v in self.headers.items()}
        return httpx.Response(self.status, json=self.body, headers=headers)


def whatsapp(make: MakeSettings, recorder: Recorder) -> WhatsAppProvider:
    settings = make(whatsapp_access_token="wa-token", whatsapp_phone_number_id="1055")
    return WhatsAppProvider(settings, httpx.MockTransport(recorder))


async def test_whatsapp_template_message(make_settings: MakeSettings) -> None:
    recorder = Recorder(body={"messages": [{"id": "wamid.X", "message_status": "accepted"}]})
    provider = whatsapp(make_settings, recorder)
    sent = message("whatsapp", subject="diwali_offer:en_US", parameters=["Asha\n\tK", ""])
    assert await provider.send(sent) == "wamid.X"
    [request] = recorder.requests
    assert str(request.url) == "https://graph.facebook.com/v23.0/1055/messages"
    assert request.headers["authorization"] == "Bearer wa-token"
    assert json.loads(request.content) == {
        "messaging_product": "whatsapp",
        "recipient_type": "individual",
        "to": "919876543210",
        "type": "template",
        "template": {
            "name": "diwali_offer",
            "language": {"code": "en_US"},
            "components": [
                {
                    "type": "body",
                    "parameters": [{"type": "text", "text": "Asha K"}, {"type": "text", "text": "-"}],
                }
            ],
        },
        "biz_opaque_callback_data": "r" * 64,
    }


@pytest.mark.parametrize(
    ("status", "body", "error"),
    [
        (400, {"error": {"code": 131026, "message": "undeliverable"}}, PermanentError),
        (404, {"error": {"code": 132001, "message": "no template"}}, PermanentError),
        (400, {"error": {"code": 130429, "message": "rate limit"}}, TransientError),
        (401, {"error": {"code": 190, "message": "token expired"}}, TransientError),
        (400, {"error": {"code": 999, "message": "x", "is_transient": True}}, TransientError),
        (429, None, TransientError),
        (503, None, TransientError),
        (504, None, UnknownOutcomeError),
        (200, {"messages": []}, UnknownOutcomeError),
    ],
)
async def test_whatsapp_errors(
    make_settings: MakeSettings, status: int, body: Any, error: type[Exception]
) -> None:
    with pytest.raises(error):
        await whatsapp(make_settings, Recorder(status, body)).send(message("whatsapp", subject="t"))


async def test_whatsapp_opt_out_is_suppressed(make_settings: MakeSettings) -> None:
    recorder = Recorder(400, {"error": {"code": 131050, "message": "user stopped marketing"}})
    with pytest.raises(PermanentError) as caught:
        await whatsapp(make_settings, recorder).send(message("whatsapp", subject="t"))
    assert caught.value.suppress == "unsubscribed"


@pytest.mark.parametrize(
    ("exc", "error"),
    [
        (httpx.ConnectError("https://secret"), TransientError),
        (httpx.ConnectTimeout("x"), TransientError),
        (httpx.ReadTimeout("https://secret"), UnknownOutcomeError),
        (httpx.RemoteProtocolError("x"), UnknownOutcomeError),
    ],
)
async def test_network_errors_and_secrets(
    make_settings: MakeSettings, exc: Exception, error: type[Exception]
) -> None:
    with pytest.raises(error) as caught:
        await whatsapp(make_settings, Recorder(exc=exc)).send(message("whatsapp", subject="t"))
    assert "secret" not in str(caught.value)


async def test_retry_after(make_settings: MakeSettings) -> None:
    with pytest.raises(TransientError) as caught:
        await whatsapp(make_settings, Recorder(429, retry_after="120")).send(message("whatsapp", subject="t"))
    assert caught.value.retry_after == 120


def sms(make: MakeSettings, recorder: Recorder, **values: object) -> HttpSmsProvider:
    settings = make(
        **{
            "sms_api_url": "https://sms.example.com/send",
            "sms_api_key": "sms-key",
            "sms_sender_id": "ACMEPH",
            "sms_dlt_entity_id": "1101234567890",
            "sms_dlt_template_id": "1107000000001",
            "sms_message_id_path": "data.0.id",
            **values,
        }
    )
    return HttpSmsProvider(settings, httpx.MockTransport(recorder))


async def test_sms_json_request_with_dlt_ids(make_settings: MakeSettings) -> None:
    recorder = Recorder(body={"data": [{"id": 77}]})
    provider = sms(make_settings, recorder)
    hostile = 'Hi {api_key} ", "to": "+910000000000'
    assert await provider.send(message("sms", subject=None, text=hostile)) == "77"
    [request] = recorder.requests
    assert request.headers["authorization"] == "Bearer sms-key"
    assert json.loads(request.content) == {
        "to": "+919876543210",
        "sender": "ACMEPH",
        "message": hostile,
        "entity_id": "1101234567890",
        "template_id": "1107000000001",
        "reference": "r" * 64,
    }
    await provider.send(message("sms", subject="1107999999999"))
    assert json.loads(recorder.requests[1].content)["template_id"] == "1107999999999"


async def test_sms_form_request(make_settings: MakeSettings) -> None:
    recorder = Recorder(body={})
    provider = sms(
        make_settings,
        recorder,
        sms_format="form",
        sms_headers="{}",
        sms_payload='{"key": "{api_key}", "mobile": "{to_digits}", "sender": "{sender_id}", "text": "{text}"}',
        sms_message_id_path=None,
    )
    assert await provider.send(message("sms", subject=None, text="a&b=c")) is None
    assert recorder.requests[0].content == b"key=sms-key&mobile=919876543210&sender=ACMEPH&text=a%26b%3Dc"


async def test_sms_errors(make_settings: MakeSettings) -> None:
    for status, body, error in (
        (400, {}, PermanentError),
        (500, {}, TransientError),
        (200, {"error": "no balance"}, UnknownOutcomeError),
    ):
        with pytest.raises(error):
            await sms(make_settings, Recorder(status, body)).send(message("sms", subject=None))
    with pytest.raises(ValueError, match="unknown placeholder"):
        sms(make_settings, Recorder(), sms_payload='{"a": "{password}"}')
    with pytest.raises(ValueError, match="SMS_SENDER_ID"):
        sms(make_settings, Recorder(), sms_sender_id=None)
