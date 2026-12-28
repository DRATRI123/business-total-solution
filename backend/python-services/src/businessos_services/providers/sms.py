import json
import re
from typing import Any

import httpx

from ..config import Settings
from ..contacts import Channel
from . import http
from .base import OutgoingMessage, UnknownOutcomeError

_PLACEHOLDER = re.compile(r"\{([a-z_]+)\}")
PLACEHOLDERS = {
    "to",
    "to_digits",
    "text",
    "sender_id",
    "api_key",
    "dlt_entity_id",
    "dlt_template_id",
    "reference",
}


def _fill(node: Any, values: dict[str, str]) -> Any:
    """Fills placeholders inside parsed JSON values, so a message can never alter the structure."""
    if isinstance(node, str):
        return _PLACEHOLDER.sub(lambda m: values[m[1]], node)
    if isinstance(node, list):
        return [_fill(v, values) for v in node]
    if isinstance(node, dict):
        return {k: _fill(v, values) for k, v in node.items()}
    return node


def _lookup(node: Any, path: str) -> str | None:
    for part in path.split("."):
        if isinstance(node, dict):
            node = node.get(part)
        elif isinstance(node, list) and part.isdigit() and int(part) < len(node):
            node = node[int(part)]
        else:
            return None
    return str(node) if isinstance(node, str | int) and node != "" else None


class HttpSmsProvider:
    """One POST per message to any gateway. Request shape comes from SMS_HEADERS and SMS_PAYLOAD."""

    name = "http_sms"
    channel: Channel = "sms"
    sandbox = False

    def __init__(self, settings: Settings, transport: httpx.AsyncBaseTransport | None = None) -> None:
        if not settings.sms_api_url:
            raise ValueError("SMS_API_URL is required")
        self._settings = settings
        self._url = settings.sms_api_url
        self._headers = json.loads(settings.sms_headers)
        self._payload = json.loads(settings.sms_payload)
        used = set(_PLACEHOLDER.findall(settings.sms_headers + settings.sms_payload))
        if unknown := used - PLACEHOLDERS:
            raise ValueError(
                f"unknown placeholder in SMS_HEADERS or SMS_PAYLOAD: {', '.join(sorted(unknown))}"
            )
        if "api_key" in used and settings.sms_api_key is None:
            raise ValueError("SMS_API_KEY is required by SMS_HEADERS or SMS_PAYLOAD")
        if "sender_id" in used and settings.sms_sender_id is None:
            raise ValueError("SMS_SENDER_ID is required by SMS_PAYLOAD")
        self._http = http.client(settings.provider_timeout_seconds, transport)

    async def send(self, m: OutgoingMessage) -> str | None:
        s = self._settings
        values = {
            "to": m.recipient,
            "to_digits": m.recipient.removeprefix("+"),
            "text": m.text,
            "sender_id": s.sms_sender_id or "",
            "api_key": s.sms_api_key.get_secret_value() if s.sms_api_key else "",
            "dlt_entity_id": s.sms_dlt_entity_id or "",
            "dlt_template_id": m.subject or s.sms_dlt_template_id or "",
            "reference": m.reference,
        }
        body = _fill(self._payload, values)
        encoded: dict[str, Any] = {"json": body} if s.sms_format == "json" else {"data": body}
        response = await http.post(self._http, self._url, headers=_fill(self._headers, values), **encoded)
        if not response.is_success:
            raise http.failure(response, "")
        if s.sms_message_id_path is None:
            return None
        message_id = _lookup(http.json_body(response), s.sms_message_id_path)
        if message_id is None:
            # Many gateways answer 200 with an error inside; without the id nothing proves a send.
            raise UnknownOutcomeError("the SMS gateway answered without a message id")
        return message_id

    async def aclose(self) -> None:
        await self._http.aclose()
