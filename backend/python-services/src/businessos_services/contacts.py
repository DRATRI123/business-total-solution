import re
from typing import Literal

type Channel = Literal["email", "sms", "whatsapp"]

_EMAIL = re.compile(
    r"[a-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@"
    r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]"
)
_PHONE_PUNCTUATION = re.compile(r"[\s().\-]")
_INDIAN_MOBILE = re.compile(r"91[6-9][0-9]{9}")


def normalize_email(value: str | None) -> str | None:
    v = (value or "").strip().lower()
    local = v.partition("@")[0]
    if len(v) > 254 or not _EMAIL.fullmatch(v) or local[0] == "." or local[-1] == "." or ".." in local:
        return None
    return v


def normalize_phone(value: str | None, country_code: str) -> str | None:
    """E.164 (+919876543210), or None when it cannot be a mobile number."""
    v = _PHONE_PUNCTUATION.sub("", value or "")
    if v.startswith("+"):
        digits = v[1:]
    elif v.startswith("00"):
        digits = v[2:]
    elif v.startswith("0"):
        digits = country_code + v[1:]
    elif len(v) <= 10:
        digits = country_code + v
    else:
        digits = v
    if not (digits.isascii() and digits.isdigit() and 8 <= len(digits) <= 15) or digits[0] == "0":
        return None
    if digits.startswith("91") and not _INDIAN_MOBILE.fullmatch(digits):
        return None
    return f"+{digits}"


def normalize(channel: Channel, value: str | None, country_code: str) -> str | None:
    return normalize_email(value) if channel == "email" else normalize_phone(value, country_code)
