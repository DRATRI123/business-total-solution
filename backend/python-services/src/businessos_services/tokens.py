"""Signed references to one message. Each purpose has its own key, so a token made for a delivery
callback (visible in an email's Message-ID) can never unsubscribe anybody."""

import base64
import binascii
import hashlib
import hmac
import re
from typing import Literal, NamedTuple
from uuid import UUID

type Purpose = Literal["unsubscribe", "callback"]

_MAC = 16
_TOKEN = re.compile(r"[A-Za-z0-9_-]{64}")


class MessageRef(NamedTuple):
    org: UUID
    message: UUID


def _mac(secret: str, purpose: Purpose, payload: bytes) -> bytes:
    key = hmac.digest(secret.encode(), f"businessos/marketing/{purpose}/v1".encode(), hashlib.sha256)
    return hmac.digest(key, payload, hashlib.sha256)[:_MAC]


def sign(secret: str, purpose: Purpose, ref: MessageRef) -> str:
    payload = ref.org.bytes + ref.message.bytes
    return base64.urlsafe_b64encode(payload + _mac(secret, purpose, payload)).decode()


def verify(secret: str, purpose: Purpose, token: str) -> MessageRef | None:
    if not _TOKEN.fullmatch(token):
        return None
    try:
        raw = base64.urlsafe_b64decode(token)
    except binascii.Error:
        return None
    payload, mac = raw[:32], raw[32:]
    if not hmac.compare_digest(mac, _mac(secret, purpose, payload)):
        return None
    return MessageRef(UUID(bytes=payload[:16]), UUID(bytes=payload[16:]))
