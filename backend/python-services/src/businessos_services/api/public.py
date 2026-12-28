"""Unauthenticated routes. Each one proves itself with a signature before the database is touched."""

import hashlib
import hmac
import html
import json
import re
import time
from typing import Annotated, Any, Literal

from fastapi import APIRouter, Header, Query, Request, Response
from fastapi.responses import HTMLResponse, PlainTextResponse
from pydantic import BaseModel, Field, SecretStr, ValidationError

from .. import tokens
from ..db import maybe_one
from ..errors import ApiError, invalid, not_found, unauthorized
from ..events import Event, EventHandler, Kind
from ..providers.whatsapp import OPTED_OUT
from ..suppress import suppress
from .deps import StateDep

router = APIRouter(tags=["public"])

MAX_CLOCK_DIFFERENCE = 300
STOP_WORDS = {"stop", "stop all", "stop promotions", "unsubscribe", "opt out", "optout"}
_NOT_LETTERS = re.compile(r"[^a-z]+")

_PAGE_HEADERS = {
    "Cache-Control": "no-store",
    "Referrer-Policy": "no-referrer",
    "X-Content-Type-Options": "nosniff",
    "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; form-action 'self';"
    " frame-ancestors 'none'; base-uri 'none'",
}


def _page(title: str, content: str, status: int = 200) -> HTMLResponse:
    return HTMLResponse(
        f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{html.escape(title)}</title>'
        '<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex">'
        "<style>body{font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:15vh auto;padding:0 1rem;"
        "color:#1a1a1a}button{font:inherit;padding:.6rem 1.2rem;border:0;border-radius:6px;background:#1a1a1a;"
        f"color:#fff}}</style></head><body><h1>{html.escape(title)}</h1>{content}</body></html>",
        status_code=status,
        headers=_PAGE_HEADERS,
    )


def _mask(address: str) -> str:
    if "@" in address:
        local, _, domain = address.partition("@")
        return f"{local[0]}***@{domain}"
    return f"***{address[-4:]}"


async def _unsubscribe(state: StateDep, token: str, *, confirm: bool) -> HTMLResponse:
    invalid_link = _page(
        "This link is not valid", "<p>Please use the link from the latest message you received.</p>", 404
    )
    ref = tokens.verify(state.settings.link_secret, "unsubscribe", token)
    if ref is None:
        return invalid_link
    async with state.db.tenant(ref.org) as conn:
        row = await maybe_one(
            conn,
            "SELECT m.recipient, c.channel, coalesce(o.legal_name, o.name) AS business FROM campaign_messages m"
            " JOIN campaigns c ON c.id = m.campaign_id JOIN organizations o ON o.id = m.organization_id"
            " WHERE m.id = %s",
            (ref.message,),
        )
        if row is None:
            return invalid_link
        if confirm:
            await suppress(conn, row["channel"], row["recipient"], "unsubscribed")
    who, business = html.escape(_mask(row["recipient"])), html.escape(row["business"])
    if confirm:
        return _page("You are unsubscribed", f"<p>{who} will get no more marketing from {business}.</p>")
    return _page(
        "Unsubscribe?",
        f"<p>Stop marketing messages from {business} to {who}?</p>"
        '<form method="post"><button type="submit">Unsubscribe</button></form>',
    )


@router.get("/unsubscribe/{token}", response_class=HTMLResponse)
async def unsubscribe_page(state: StateDep, token: str) -> Response:
    # Mail scanners open links, so opening one must not change anything.
    return await _unsubscribe(state, token, confirm=False)


@router.post("/unsubscribe/{token}", response_class=HTMLResponse)
async def unsubscribe(state: StateDep, token: str) -> Response:
    return await _unsubscribe(state, token, confirm=True)


def _verified(secret: SecretStr | None, signed: bytes, signature: str | None) -> None:
    """Expects `sha256=<hex HMAC-SHA256>`."""
    if secret is None:
        raise not_found("webhook")
    expected = "sha256=" + hmac.new(secret.get_secret_value().encode(), signed, hashlib.sha256).hexdigest()
    if not hmac.compare_digest(expected.encode(), (signature or "").encode()):
        raise ApiError(401, "UNAUTHORIZED", "invalid signature")


class WebhookResult(BaseModel):
    processed: int
    ignored: int = Field(description="Events that match no message.")


async def _apply(state: StateDep, events: list[Event]) -> WebhookResult:
    handler = EventHandler(state.db, state.settings.link_secret, state.settings.default_country_code)
    processed = 0
    for event in events:
        processed += await handler.apply(event)
    return WebhookResult(processed=processed, ignored=len(events) - processed)


# -------------------------------------------------------------------- WhatsApp (Meta)


@router.get("/webhooks/whatsapp", response_class=PlainTextResponse)
async def whatsapp_handshake(
    state: StateDep,
    mode: Annotated[str, Query(alias="hub.mode")] = "",
    verify_token: Annotated[str, Query(alias="hub.verify_token")] = "",
    challenge: Annotated[str, Query(alias="hub.challenge", max_length=200)] = "",
) -> str:
    expected = state.settings.whatsapp_verify_token
    if expected is None:
        raise not_found("webhook")
    same = hmac.compare_digest(verify_token.encode(), expected.get_secret_value().encode())
    if mode != "subscribe" or not same:
        raise ApiError(403, "FORBIDDEN", "wrong verify token")
    return challenge


@router.post("/webhooks/whatsapp")
async def whatsapp_events(
    state: StateDep, request: Request, x_hub_signature_256: Annotated[str | None, Header()] = None
) -> WebhookResult:
    raw = await request.body()
    _verified(state.settings.whatsapp_app_secret, raw, x_hub_signature_256)
    try:
        payload = json.loads(raw)
    except ValueError:
        raise invalid("body", "not JSON") from None
    return await _apply(state, whatsapp_payload(payload, state.settings.whatsapp_phone_number_id))


def _dicts(value: Any) -> list[dict[str, Any]]:
    return [v for v in value if isinstance(v, dict)] if isinstance(value, list) else []


def _dict(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def _text(value: Any) -> str | None:
    return value if isinstance(value, str) and value and "\x00" not in value else None


def whatsapp_payload(payload: Any, phone_number_id: str | None) -> list[Event]:
    """Status updates, STOP replies and marketing preferences. Anything else is skipped."""
    events: list[Event] = []
    for entry in _dicts(_dict(payload).get("entry")):
        for change in _dicts(entry.get("changes")):
            value = _dict(change.get("value"))
            if phone_number_id and _dict(value.get("metadata")).get("phone_number_id") != phone_number_id:
                continue
            events += [e for s in _dicts(value.get("statuses")) for e in _whatsapp_status(s)]
            events += [e for m in _dicts(value.get("messages")) if (e := _whatsapp_stop(m))]
            for preference in _dicts(value.get("user_preferences")):
                sender = _text(preference.get("wa_id"))
                if sender and preference.get("value") == "stop":
                    events.append(Event("unsubscribed", "whatsapp", address=f"+{sender}"))
    return events


_WHATSAPP_STATUS: dict[str, Kind] = {
    "sent": "sent",
    "delivered": "delivered",
    "read": "opened",
    "failed": "failed",
}


def _whatsapp_status(status: dict[str, Any]) -> list[Event]:
    kind = _WHATSAPP_STATUS.get(str(status.get("status")))
    if kind is None:
        return []
    reference, message_id = _text(status.get("biz_opaque_callback_data")), _text(status.get("id"))
    if kind != "failed":
        return [Event(kind, "whatsapp", reference, message_id)]
    errors = _dicts(status.get("errors"))
    error = errors[0] if errors else {}
    detail = f"WhatsApp error {error.get('code')}: {error.get('title')}".replace("\x00", "")
    events = [Event("failed", "whatsapp", reference, message_id, detail=detail)]
    if error.get("code") == OPTED_OUT:
        events.append(Event("unsubscribed", "whatsapp", reference, message_id))
    return events


def _whatsapp_stop(message: dict[str, Any]) -> Event | None:
    texts = [
        _dict(message.get("text")).get("body"),
        _dict(message.get("button")).get("text"),
        _dict(_dict(message.get("interactive")).get("button_reply")).get("title"),
    ]
    words = {_NOT_LETTERS.sub(" ", t.lower()).strip() for t in texts if isinstance(t, str)}
    sender = _text(message.get("from"))
    if sender is None or not words & STOP_WORDS:
        return None
    replied_to = _text(_dict(message.get("context")).get("id"))
    return Event("unsubscribed", "whatsapp", provider_message_id=replied_to, address=f"+{sender}")


# -------------------------------------------------------------------- generic email / SMS events


class GenericEvent(BaseModel):
    event: Kind
    reference: Annotated[str, Field(max_length=200)] | None = None
    message_id: Annotated[str, Field(max_length=500, pattern=r"^[^\x00]+$")] | None = None
    address: Annotated[str, Field(max_length=254)] | None = None
    detail: Annotated[str, Field(max_length=500, pattern=r"^[^\x00]*$")] | None = None


class GenericEvents(BaseModel):
    events: Annotated[list[GenericEvent], Field(max_length=1000)]


@router.post("/webhooks/{provider}")
async def generic_events(
    state: StateDep,
    provider: Literal["email", "sms"],
    request: Request,
    x_timestamp: Annotated[str | None, Header()] = None,
    x_signature: Annotated[str | None, Header()] = None,
) -> WebhookResult:
    secret = state.settings.email_webhook_secret if provider == "email" else state.settings.sms_webhook_secret
    raw = await request.body()
    timestamp = x_timestamp or ""
    _verified(secret, timestamp.encode() + b"." + raw, x_signature)
    if (
        not re.fullmatch(r"[0-9]{1,12}", timestamp)
        or abs(time.time() - int(timestamp)) > MAX_CLOCK_DIFFERENCE
    ):
        raise unauthorized()
    try:
        batch = GenericEvents.model_validate_json(raw)
    except ValidationError as e:
        first = e.errors(include_input=False, include_url=False)[0]
        raise invalid(".".join(str(p) for p in first["loc"]) or "body", first["msg"]) from None
    return await _apply(
        state,
        [Event(e.event, provider, e.reference, e.message_id, e.address, e.detail) for e in batch.events],
    )
