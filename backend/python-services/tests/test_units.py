import re
from uuid import uuid4

import pytest
from pydantic import ValidationError

from businessos_services import templates, tokens
from businessos_services.contacts import normalize_email, normalize_phone
from businessos_services.forecast import forecast
from businessos_services.ids import uuid7
from businessos_services.schemas import CampaignInput
from businessos_services.segments import Rules

from .conftest import MakeSettings


def test_uuid7() -> None:
    a = uuid7()
    assert a.version == 7
    assert a.variant == "specified in RFC 4122"


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        (" Asha@Example.COM ", "asha@example.com"),
        ("a@b", None),
        ("a@example.com\r\nBcc: x@example.com", None),
        ("a@example.com, b@example.com", None),
        ("<a@example.com>", None),
        (".a@example.com", None),
        ("", None),
        (None, None),
    ],
)
def test_normalize_email(raw: str | None, expected: str | None) -> None:
    assert normalize_email(raw) == expected


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("98765 43210", "+919876543210"),
        ("098765-43210", "+919876543210"),
        ("+91 98765 43210", "+919876543210"),
        ("919876543210", "+919876543210"),
        ("0091 9876543210", "+919876543210"),
        ("022 2345 6789", None),  # landline
        ("12345", None),
        ("+1 415 555 0100", "+14155550100"),
        ("call me", None),
        ("٩٨٧٦٥٤٣٢١٠", None),
        (None, None),
    ],
)
def test_normalize_phone(raw: str | None, expected: str | None) -> None:
    assert normalize_phone(raw, "91") == expected


def test_template_whitelist_and_missing_values() -> None:
    assert templates.problem("Hi {{ name }} from {{business_name}}") is None
    for bad in ("{{password}}", "{{name.__class__}}", "{{name", "name}}", "{{}}"):
        assert templates.problem(bad), bad
    values = templates.values(" ", None, "Acme")
    assert templates.render("Hi {{contact_person}}", values) == "Hi Customer"
    # a name that looks like a template, or a header, stays text
    hostile = templates.values("{{business_name}}\r\nBcc: x", None, "Acme")
    assert templates.render("{{name}}", hostile) == "{{business_name}} Bcc: x"
    assert templates.positional("{{name}} {{business_name}} {{name}}", values) == [
        "Customer",
        "Acme",
        "Customer",
    ]


def test_tokens_are_bound_to_purpose_and_secret() -> None:
    ref = tokens.MessageRef(uuid4(), uuid4())
    token = tokens.sign("k" * 32, "unsubscribe", ref)
    assert re.fullmatch(r"[A-Za-z0-9_-]{64}", token)
    assert tokens.verify("k" * 32, "unsubscribe", token) == ref
    assert tokens.verify("k" * 32, "callback", token) is None
    assert tokens.verify("j" * 32, "unsubscribe", token) is None
    for i in (0, 25, 63):
        changed = token[:i] + ("A" if token[i] != "A" else "B") + token[i + 1 :]
        assert tokens.verify("k" * 32, "unsubscribe", changed) is None
    assert tokens.verify("k" * 32, "unsubscribe", "é" * 64) is None


@pytest.mark.parametrize(
    "rule",
    [
        {"field": "name", "op": "eq", "value": "x"},
        {"field": "p.id; DROP TABLE parties", "op": "eq", "value": "x"},
        {"field": "state_code", "op": "= '27' OR 1=1 --", "value": "27"},
        {"field": "state_code", "op": "eq", "value": "27' OR '1'='1"},
        {"field": "state_code", "op": "gte", "value": "27"},
        {"field": "state_code", "op": "eq", "value": ["27"]},
        {"field": "state_code", "op": "in", "value": []},
        {"field": "customer_type", "op": "in", "value": ["retailer", "x' OR true"]},
        {"field": "territory_id", "op": "eq", "value": "1 OR 1=1"},
        {"field": "order_count", "op": "gte", "value": "1; SELECT 1"},
        {"field": "order_count", "op": "gte", "value": True},
        {"field": "order_count", "op": "gte", "value": 1.5},
        {"field": "total_spent", "op": "gte", "value": "NaN"},
        {"field": "total_spent", "op": "gte", "value": "1e999"},
        {"field": "bought_variant_id", "op": "gte", "value": str(uuid4())},
        {"field": "order_count", "op": "gte", "value": 1, "sql": "x"},
    ],
)
def test_segment_rules_reject(rule: dict[str, object]) -> None:
    with pytest.raises(ValidationError):
        Rules.model_validate({"all": [rule]})


@pytest.mark.parametrize(
    ("values", "problem"),
    [
        ({"channel": "email", "subject": None}, "subject"),
        ({"channel": "email", "subject": "a\r\nBcc: b@example.com"}, "subject"),
        ({"channel": "email", "subject": "{{secret}}"}, "subject"),
        ({"channel": "email", "subject": "a", "body": "{{secret}}"}, "body"),
        ({"channel": "whatsapp", "subject": None}, "subject"),
        ({"channel": "whatsapp", "subject": "Not A Template"}, "subject"),
        ({"channel": "sms", "subject": "abc"}, "subject"),
        ({"channel": "sms", "body": "x" * 1001}, "body"),
    ],
)
def test_campaign_input_reject(values: dict[str, object], problem: str) -> None:
    with pytest.raises(ValidationError, match=f"{problem}: "):
        CampaignInput.model_validate({"name": "n", "segment_id": uuid4(), "body": "b", **values})


@pytest.mark.parametrize(
    ("values", "problem"),
    [
        ({"jwt_secret": "short"}, "32 characters"),
        ({"allowed_origins": "*"}, "exact origins"),
        ({"smtp_host": "smtp.example.com"}, "SMTP_FROM"),
        ({"smtp_from": "a@example.com"}, "SMTP_HOST"),
        (
            {"smtp_host": "h", "smtp_from": "a@example.com", "marketing_public_url": None},
            "MARKETING_PUBLIC_URL",
        ),
        ({"smtp_username": "u"}, "SMTP_PASSWORD"),
        ({"whatsapp_access_token": "t"}, "WHATSAPP_PHONE_NUMBER_ID"),
        ({"sms_api_key": "k"}, "SMS_API_URL"),
        ({"sms_api_url": "http://sms.example.com"}, "https"),
        ({"marketing_public_url": "http://shop.example"}, "https"),
        (
            {"smtp_host": "smtp.example.com", "smtp_from": "a@example.com", "smtp_security": "none"},
            "localhost only",
        ),
        ({"worker_stuck_after_seconds": 30}, "3 times"),
    ],
)
def test_bad_configuration(make_settings: MakeSettings, values: dict[str, object], problem: str) -> None:
    with pytest.raises(ValidationError, match=problem) as error:
        make_settings(**values)
    assert "short" not in str(error.value)


def test_forecast_steady_demand() -> None:
    result = forecast([70.0] * 30, 30)
    assert result.quantity is not None
    assert abs(result.quantity - 300) < 1
    assert result.error_percent == 0
    assert result.backtests == 18


def test_forecast_follows_a_level_change() -> None:
    result = forecast([10.0] * 20 + [100.0] * 16, 7)
    assert result.quantity is not None
    assert 80 < result.quantity <= 100


def test_forecast_uses_the_season_only_with_enough_history() -> None:
    year = [5.0] * 26 + [100.0] * 26
    seasonal = forecast(year * 3, 28)
    assert seasonal.method == "seasonal_naive"
    assert seasonal.error_percent == 0
    assert seasonal.quantity == 20
    assert forecast(year, 28).method != "seasonal_naive"


@pytest.mark.parametrize(
    ("history", "days", "reason"),
    [
        ([], 30, "0 weeks"),
        ([5.0] * 10, 30, "10 weeks of history, 16 needed"),
        ([0.0] * 40 + [9.0], 7, "sold in 1 weeks"),
        ([5.0] * 30, 180, "30 weeks of history"),
    ],
)
def test_forecast_admits_missing_data(history: list[float], days: int, reason: str) -> None:
    result = forecast(history, days)
    assert result.quantity is None
    assert result.method is None
    assert result.reason is not None
    assert reason in result.reason


def test_forecast_error_is_null_when_nothing_sold_lately() -> None:
    result = forecast([10.0] * 10 + [0.0] * 60, 7)
    assert result.quantity is not None
    assert result.quantity < 1
    assert result.error_percent is None
