import re

import httpx

from ..config import Settings
from ..contacts import Channel
from . import http
from .base import OutgoingMessage, PermanentError, TransientError, UnknownOutcomeError

TEMPLATE = re.compile(r"(?P<name>[a-z0-9_]{1,512})(?::(?P<language>[a-z]{2,3}(?:_[A-Z]{2})?))?")
OPTED_OUT = 131050
# Throughput, spam and pair limits, temporary service errors, expired access token.
_TRANSIENT = {1, 2, 4, 190, 80007, 130429, 131000, 131016, 131048, 131056, 131057, 133004}
_SPACES = re.compile(r"\s+")


class WhatsAppProvider:
    """WhatsApp Business Cloud API. Marketing must use a template approved by Meta."""

    name = "whatsapp_cloud"
    channel: Channel = "whatsapp"
    sandbox = False

    def __init__(self, settings: Settings, transport: httpx.AsyncBaseTransport | None = None) -> None:
        if not settings.whatsapp_access_token or not settings.whatsapp_phone_number_id:
            raise ValueError("WHATSAPP_ACCESS_TOKEN and WHATSAPP_PHONE_NUMBER_ID are required")
        self._url = (
            f"https://graph.facebook.com/{settings.whatsapp_api_version}"
            f"/{settings.whatsapp_phone_number_id}/messages"
        )
        self._headers = {"Authorization": f"Bearer {settings.whatsapp_access_token.get_secret_value()}"}
        self._http = http.client(settings.provider_timeout_seconds, transport)

    async def send(self, m: OutgoingMessage) -> str | None:
        template = TEMPLATE.fullmatch(m.subject or "")
        if template is None:
            raise PermanentError("the campaign has no valid WhatsApp template name")
        payload: dict[str, object] = {
            "messaging_product": "whatsapp",
            "recipient_type": "individual",
            "to": m.recipient.removeprefix("+"),
            "type": "template",
            "template": {
                "name": template["name"],
                "language": {"code": template["language"] or "en"},
                "components": [
                    {
                        "type": "body",
                        "parameters": [
                            {"type": "text", "text": _SPACES.sub(" ", p) or "-"} for p in m.parameters
                        ],
                    }
                ]
                if m.parameters
                else [],
            },
            "biz_opaque_callback_data": m.reference,
        }
        response = await http.post(self._http, self._url, headers=self._headers, json=payload)
        body = http.json_body(response)
        if not response.is_success:
            raise self._error(response, body)
        try:
            return str(body["messages"][0]["id"])
        except (KeyError, IndexError, TypeError):
            raise UnknownOutcomeError("WhatsApp accepted the request without a message id") from None

    @staticmethod
    def _error(response: httpx.Response, body: object) -> Exception:
        error = body.get("error") if isinstance(body, dict) else None
        if not isinstance(error, dict) or not isinstance(error.get("code"), int):
            return http.failure(response, "")
        code = error["code"]
        text = f"WhatsApp error {code}: {str(error.get('message', ''))[:300]}"
        if code == OPTED_OUT:
            return PermanentError(text, suppress="unsubscribed")
        if code in _TRANSIENT or error.get("is_transient") is True:
            return TransientError(text, retry_after=http.retry_after(response))
        if response.status_code >= 500 or response.status_code == 429:
            return http.failure(response, text)
        return PermanentError(text)

    async def aclose(self) -> None:
        await self._http.aclose()
