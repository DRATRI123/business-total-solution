from datetime import UTC, datetime, timedelta
from typing import Any
from uuid import uuid4

import httpx
import pytest

from businessos_services.db import Database

from .conftest import MakeClient, MakeSettings
from .factory import Org, access_token

ALL: dict[str, Any] = {"all": []}


def campaign_body(segment: str, **values: Any) -> dict[str, Any]:
    return {
        "name": "Diwali",
        "channel": "email",
        "segment_id": segment,
        "subject": "Hi",
        "body": "Hello {{name}}",
        **values,
    }


async def make_segment(client: httpx.AsyncClient, org: Org, rules: dict[str, Any] = ALL) -> str:
    r = await client.post("/segments", headers=org.auth, json={"name": f"s{uuid4()}", "rules": rules})
    assert r.status_code == 201, r.text
    return str(r.json()["id"])


async def test_health_and_openapi(client: httpx.AsyncClient) -> None:
    assert (await client.get("http://test/health")).status_code == 204
    spec = (await client.get("/openapi.json")).json()
    paths = {p.removeprefix("/api/marketing/v1") for p in spec["paths"]}
    assert paths == {
        "/segments",
        "/segments/preview",
        "/segments/{segment_id}",
        "/campaigns",
        "/campaigns/{campaign_id}",
        "/campaigns/{campaign_id}/schedule",
        "/campaigns/{campaign_id}/cancel",
        "/campaigns/{campaign_id}/messages",
        "/suppressions",
        "/suppressions/{suppression_id}",
        "/insights/repeat-purchase",
        "/insights/customers",
        "/insights/demand-forecast",
        "/providers",
        "/unsubscribe/{token}",
        "/webhooks/whatsapp",
        "/webhooks/{provider}",
    }


async def test_authentication(client: httpx.AsyncClient, org: Org, other_org: Org) -> None:
    bad = [
        "",
        "Bearer x",
        f"Bearer {access_token(org.user, org.id, secret='x' * 40)}",
        f"Bearer {access_token(org.user, org.id, aud='other')}",
        f"Bearer {access_token(org.user, org.id, exp=1)}",
        f"Bearer {access_token(org.user, org.id, exp=None)}",
        f"Bearer {access_token(org.user, org.id, org=None)}",
        f"Bearer {access_token(org.user, org.id, org=5)}",
        # a real user, but of another organization
        f"Bearer {access_token(org.user, other_org.id)}",
    ]
    for header in bad:
        r = await client.get("/segments", headers={"Authorization": header})
        assert r.status_code == 401, header
        assert r.json()["error"]["code"] == "UNAUTHORIZED"
    assert (await client.get("/segments", headers=org.auth)).status_code == 200
    await org.run("UPDATE users SET is_active = false WHERE id = %s", (org.user,))
    assert (await client.get("/segments", headers=org.auth)).status_code == 401


async def test_permissions(client: httpx.AsyncClient, org: Org) -> None:
    reader = await org.user_with("marketing.read")
    manager = await org.user_with("marketing.manage")
    reports = await org.user_with("reports.read")
    some = uuid4()
    body = campaign_body(str(some))
    routes: list[tuple[str, str, Any, dict[str, str]]] = [
        ("GET", "/segments", None, reader),
        ("POST", "/segments/preview", {"rules": ALL}, reader),
        ("GET", "/campaigns", None, reader),
        ("GET", f"/campaigns/{some}", None, reader),
        ("GET", f"/campaigns/{some}/messages", None, reader),
        ("GET", "/insights/repeat-purchase", None, reader),
        ("GET", "/insights/customers", None, reader),
        ("GET", "/providers", None, reader),
        ("GET", "/insights/demand-forecast", None, reports),
        ("POST", "/segments", {"name": "x", "rules": ALL}, manager),
        ("PUT", f"/segments/{some}", {"name": "x", "rules": ALL}, manager),
        ("DELETE", f"/segments/{some}", None, manager),
        ("POST", "/campaigns", body, manager),
        ("PUT", f"/campaigns/{some}", body, manager),
        ("POST", f"/campaigns/{some}/schedule", None, manager),
        ("POST", f"/campaigns/{some}/cancel", None, manager),
        ("GET", "/suppressions", None, manager),
        ("POST", "/suppressions", {"channel": "email", "address": "a@example.com"}, manager),
        ("DELETE", f"/suppressions/{some}", None, manager),
    ]
    for method, path, json, holder in routes:
        for who in (reader, manager, reports):
            r = await client.request(method, path, json=json, headers=who)
            if who is holder:
                assert r.status_code in (200, 201, 404, 422), (method, path, r.text)
            else:
                assert r.status_code == 403, (method, path)
                assert r.json()["error"]["code"] == "FORBIDDEN"


async def test_segment_crud_and_preview(client: httpx.AsyncClient, org: Org) -> None:
    await org.customer("Asha", state_code="27")
    await org.customer("Bala", state_code="29", email_opt_in=False)
    await org.customer("Chitra", state_code="27", status="pending")
    rules = {"all": [{"field": "state_code", "op": "in", "value": ["27", "29"]}]}
    r = await client.post("/segments", headers=org.auth, json={"name": " West ", "rules": rules})
    assert r.status_code == 201
    segment = r.json()
    assert segment["name"] == "West"
    assert segment["rules"] == rules
    duplicate = await client.post("/segments", headers=org.auth, json={"name": "West", "rules": rules})
    assert (duplicate.status_code, duplicate.json()["error"]["code"]) == (409, "DUPLICATE")

    r = await client.post("/segments/preview", headers=org.auth, json={"rules": rules, "channel": "email"})
    assert r.json()["total"] == 2
    assert r.json()["reachable"] == 1
    assert {s["name"] for s in r.json()["sample"]} == {"Asha", "Bala"}
    r = await client.post("/segments/preview", headers=org.auth, json={"rules": rules})
    assert r.json()["reachable"] == 2

    changed = {"name": "All", "rules": ALL}
    r = await client.put(f"/segments/{segment['id']}", headers=org.auth, json=changed)
    assert r.json()["name"] == "All"
    page = (await client.get("/segments?q=al&per_page=500&page=0", headers=org.auth)).json()
    assert (page["total"], page["page"], page["per_page"]) == (1, 1, 200)
    assert (await client.get("/segments?q=%25", headers=org.auth)).json()["total"] == 0
    assert (await client.delete(f"/segments/{segment['id']}", headers=org.auth)).status_code == 204
    assert (await client.delete(f"/segments/{segment['id']}", headers=org.auth)).status_code == 404


async def test_validation_errors_use_the_shared_body(client: httpx.AsyncClient, org: Org) -> None:
    rules = {"all": [{"field": "state_code", "op": "eq", "value": "27' OR 1=1"}]}
    r = await client.post("/segments", headers=org.auth, json={"name": "x", "rules": rules})
    assert r.status_code == 422
    error = r.json()["error"]
    assert error["code"] == "VALIDATION_FAILED"
    assert list(error["fields"]) == ["rules.all.0"]
    segment = await make_segment(client, org)
    r = await client.post("/campaigns", headers=org.auth, json=campaign_body(segment, subject=None))
    assert r.json()["error"]["fields"] == {"subject": "required for email"}
    r = await client.post("/campaigns", headers=org.auth, json=campaign_body(str(uuid4())))
    assert r.json()["error"]["fields"] == {"segment_id": "no such segment"}
    r = await client.get("/campaigns/not-a-uuid", headers=org.auth)
    assert r.status_code == 422
    r = await client.get("/nothing", headers=org.auth)
    assert (r.status_code, r.json()["error"]["code"]) == (404, "NOT_FOUND")
    r = await client.post("/segments", headers=org.auth, content=b"x" * 1_100_000)
    assert (r.status_code, r.json()["error"]["code"]) == (413, "PAYLOAD_TOO_LARGE")
    r = await client.post("/segments", headers=org.auth, json={"name": "a\x00b", "rules": ALL})
    assert r.status_code == 422


async def test_campaign_lifecycle(client: httpx.AsyncClient, org: Org) -> None:
    segment = await make_segment(client, org)
    r = await client.post("/campaigns", headers=org.auth, json=campaign_body(segment))
    assert r.status_code == 201, r.text
    campaign = r.json()
    assert campaign["status"] == "draft"
    assert campaign["sandbox"] is True
    assert campaign["segment_name"].startswith("s")
    assert set(campaign["stats"].values()) == {0}
    path = f"/campaigns/{campaign['id']}"

    used = await client.delete(f"/segments/{segment}", headers=org.auth)
    assert (used.status_code, used.json()["error"]["code"]) == (409, "INVALID_STATE")

    later = datetime.now(UTC) + timedelta(days=1)
    r = await client.post(f"{path}/schedule", headers=org.auth, json={"scheduled_at": later.isoformat()})
    assert r.json()["status"] == "scheduled"
    assert datetime.fromisoformat(r.json()["scheduled_at"]) == later
    assert r.json()["scheduled_at"].endswith("Z")
    naive = await client.post(
        f"{path}/schedule", headers=org.auth, json={"scheduled_at": "2030-01-01T10:00:00"}
    )
    assert naive.status_code == 422
    r = await client.put(path, headers=org.auth, json=campaign_body(segment, name="New"))
    assert (r.json()["name"], r.json()["status"]) == ("New", "scheduled")
    r = await client.post(f"{path}/schedule", headers=org.auth)  # no body means now
    assert datetime.fromisoformat(r.json()["scheduled_at"]) < later

    r = await client.post(f"{path}/cancel", headers=org.auth)
    assert r.json()["status"] == "cancelled"
    for action in (
        client.post(f"{path}/cancel", headers=org.auth),
        client.post(f"{path}/schedule", headers=org.auth),
        client.put(path, headers=org.auth, json=campaign_body(segment)),
    ):
        r = await action
        assert (r.status_code, r.json()["error"]["code"]) == (409, "INVALID_STATE")
    listed = (await client.get("/campaigns?status=cancelled&channel=email", headers=org.auth)).json()
    assert [c["id"] for c in listed["items"]] == [campaign["id"]]
    assert (await client.get("/campaigns?status=draft", headers=org.auth)).json()["total"] == 0


async def test_suppressions(client: httpx.AsyncClient, org: Org) -> None:
    body = {"channel": "sms", "address": "98765 43210", "reason": "manual"}
    r = await client.post("/suppressions", headers=org.auth, json=body)
    assert (r.status_code, r.json()["address"]) == (201, "+919876543210")
    same = await client.post("/suppressions", headers=org.auth, json={**body, "address": "+919876543210"})
    assert same.json()["error"]["code"] == "DUPLICATE"
    wrong = await client.post("/suppressions", headers=org.auth, json={**body, "address": "abc"})
    assert "address" in wrong.json()["error"]["fields"]
    page = (await client.get("/suppressions?channel=sms", headers=org.auth)).json()
    assert page["total"] == 1
    r = await client.delete(f"/suppressions/{page['items'][0]['id']}", headers=org.auth)
    assert r.status_code == 204


async def test_tenant_isolation(client: httpx.AsyncClient, org: Org, other_org: Org) -> None:
    await org.customer("Secret")
    variant = await org.variant("Secret syrup")
    await org.sale(await org.customer("Buyer"), variant, 5)
    segment = await make_segment(client, org)
    campaign = (await client.post("/campaigns", headers=org.auth, json=campaign_body(segment))).json()["id"]
    block = {"channel": "email", "address": "a@example.com", "reason": "manual"}
    suppression = (await client.post("/suppressions", headers=org.auth, json=block)).json()["id"]

    them = other_org.auth
    for path in (
        "/segments",
        "/campaigns",
        "/suppressions",
        "/insights/customers",
        "/insights/demand-forecast",
    ):
        assert (await client.get(path, headers=them)).json()["total"] == 0, path
    preview = await client.post("/segments/preview", headers=them, json={"rules": ALL})
    assert preview.json()["total"] == 0
    for method, path, json in (
        ("PUT", f"/segments/{segment}", {"name": "x", "rules": ALL}),
        ("DELETE", f"/segments/{segment}", None),
        ("GET", f"/campaigns/{campaign}", None),
        ("POST", f"/campaigns/{campaign}/schedule", None),
        ("POST", f"/campaigns/{campaign}/cancel", None),
        ("GET", f"/campaigns/{campaign}/messages", None),
        ("DELETE", f"/suppressions/{suppression}", None),
    ):
        r = await client.request(method, path, json=json, headers=them)
        assert r.status_code == 404, (method, path)
    # nor can a campaign be built on someone else's segment
    r = await client.post("/campaigns", headers=them, json=campaign_body(segment))
    assert r.status_code == 422


async def test_segment_rules_against_purchases(client: httpx.AsyncClient, org: Org) -> None:
    medicines = await org.category("Medicines")
    syrups = await org.category("Syrups", medicines)
    syrup, soap = await org.variant("Syrup", syrups), await org.variant("Soap")
    asha = await org.customer("Asha")
    await org.sale(asha, syrup, 40, "10", "1000")
    part = await org.sale(asha, soap, 10, "4", "400")
    await org.refund(part, "1", "100")
    bala = await org.customer("Bala", customer_type="doctor", state_code="29")
    returned = await org.sale(bala, syrup, 5, "2", "200")
    await org.refund(returned, "2", "200")
    await org.customer("Chitra")
    await org.sale(org.walkin, syrup, 1, "5", "9999")

    async def match(field: str, op: str, value: Any) -> set[str]:
        body = {"rules": {"all": [{"field": field, "op": op, "value": value}]}}
        r = await client.post("/segments/preview", headers=org.auth, json=body)
        assert r.status_code == 200, r.text
        return {s["name"] for s in r.json()["sample"]}

    everyone = {"Asha", "Bala", "Chitra"}
    assert await match("created_days", "lte", 1) == everyone  # never the walk-in customer
    assert await match("total_spent", "eq", "1300.00") == {"Asha"}
    assert await match("total_spent", "lte", 0) == {"Bala", "Chitra"}
    assert await match("order_count", "eq", 2) == {"Asha"}
    assert await match("order_count", "eq", 0) == {"Bala", "Chitra"}  # a full return is no purchase
    assert await match("last_purchase_days", "eq", 10) == {"Asha"}
    assert await match("last_purchase_days", "gte", 11) == set()
    assert await match("bought_variant_id", "eq", str(syrup)) == {"Asha"}
    assert await match("bought_variant_id", "ne", str(syrup)) == {"Bala", "Chitra"}
    assert await match("bought_variant_id", "in", [str(syrup), str(soap)]) == {"Asha"}
    assert await match("bought_category_id", "eq", str(medicines)) == {"Asha"}  # through the subcategory
    assert await match("customer_type", "ne", "doctor") == {"Asha", "Chitra"}
    assert await match("state_code", "eq", "29") == {"Bala"}
    assert await match("territory_id", "ne", str(uuid4())) == everyone
    assert await match("territory_id", "in", [str(uuid4())]) == set()


async def test_customer_scores(client: httpx.AsyncClient, org: Org) -> None:
    variant = await org.variant()
    best = await org.customer("Best")
    for days in (1, 20, 40, 60):
        await org.sale(best, variant, days, "1", "500.50")
    r = (await client.get("/insights/customers", headers=org.auth)).json()
    assert r["items"][0]["monetary"] == "2002.00"
    assert r["items"][0]["r"] is None  # too few customers to compare
    for i in range(5):
        await org.sale(await org.customer(f"Old {i}"), variant, 200, "1", "10")
    await org.sale(org.walkin, variant, 1, "1", "99999")
    r = (await client.get("/insights/customers", headers=org.auth)).json()
    assert r["total"] == 6
    top = r["items"][0]
    assert (top["name"], top["r"], top["f"], top["m"], top["group"]) == ("Best", 5, 5, 5, "champion")
    assert (top["recency_days"], top["frequency"]) == (1, 4)
    assert {(i["r"], i["f"], i["m"], i["group"]) for i in r["items"][1:]} == {(1, 1, 1, "lost")}
    assert (await client.get("/insights/customers?q=best", headers=org.auth)).json()["total"] == 1


async def test_repeat_purchase(client: httpx.AsyncClient, org: Org) -> None:
    variant = await org.variant()
    due = await org.customer("Due")
    for days in (95, 64, 33):  # every 31 days: due 2 days ago
        await org.sale(due, variant, days)
    soon = await org.customer("Not yet")
    for days in (70, 40, 10):
        await org.sale(soon, variant, days)
    lapsed = await org.customer("Lapsed")
    for days in (220, 210, 200):
        await org.sale(lapsed, variant, days)
    new = await org.customer("New")
    for days in (30, 20, 20):  # two on one day are one purchase
        await org.sale(new, variant, days)
    r = (await client.get("/insights/repeat-purchase", headers=org.auth)).json()
    assert [i["name"] for i in r["items"]] == ["Due", "Lapsed"]
    first, second = r["items"]
    assert (first["median_interval_days"], first["overdue_days"], first["purchase_count"]) == (31.0, 2, 3)
    assert (first["likely_lapsed"], second["likely_lapsed"]) == (False, True)
    assert r["insufficient_data_count"] == 1
    r = (await client.get("/insights/repeat-purchase?within_days=20", headers=org.auth)).json()
    assert r["total"] == 3
    assert next(i for i in r["items"] if i["name"] == "Not yet")["overdue_days"] == -20


async def test_demand_forecast(client: httpx.AsyncClient, org: Org) -> None:
    buyer = await org.customer("Buyer")
    steady, sparse = await org.variant("A steady"), await org.variant("B sparse")
    await org.variant("C never sold")
    for week in range(30):
        line = await org.sale(buyer, steady, 3 + 7 * week, "15")
        await org.refund(line, "1", "1")
    await org.sale(buyer, sparse, 100, "3")
    r = (await client.get("/insights/demand-forecast?days=14", headers=org.auth)).json()
    assert (r["total"], r["days"], r["as_of"]) == (2, 14, (await org.today()).isoformat())
    good, bad = r["items"]
    assert good["forecast_quantity"] == "28.000"  # 14 a week after returns
    assert (good["insufficient_data"], good["backtest_error_percent"]) == (False, "0.0")
    assert good["method"] in ("moving_average", "exponential_smoothing")
    assert bad["insufficient_data"] is True
    assert (bad["forecast_quantity"], bad["method"]) == (None, None)
    assert "needed" in bad["reason"]
    r = (await client.get("/insights/demand-forecast?page=2&per_page=1&q=s", headers=org.auth)).json()
    assert (r["total"], len(r["items"])) == (2, 1)


async def test_providers_and_cors(
    client: httpx.AsyncClient, make_client: MakeClient, make_settings: MakeSettings, org: Org
) -> None:
    r = (await client.get("/providers", headers=org.auth)).json()
    assert {p["channel"]: (p["provider"], p["configured"], p["sandbox"]) for p in r} == dict.fromkeys(
        ("email", "sms", "whatsapp"), ("sandbox", False, True)
    )
    real = make_client(
        make_settings(smtp_host="smtp.example.com", smtp_from="a@example.com", email_webhook_secret="s" * 32)
    )
    r = (await real.get("/providers", headers=org.auth)).json()
    assert r[0] == {
        "channel": "email",
        "provider": "smtp",
        "configured": True,
        "sandbox": False,
        "webhook_configured": True,
    }
    for origin, allowed in (("http://localhost:5173", True), ("https://evil.example", False)):
        r2 = await client.get("/providers", headers={**org.auth, "Origin": origin})
        assert (r2.headers.get("access-control-allow-origin") == origin) is allowed


async def test_refuses_a_role_that_bypasses_rls(database_url: str, monkeypatch: pytest.MonkeyPatch) -> None:
    # The test role cannot create such a role, so only the answer of pg_roles is replaced.
    async def bypassing(*_: object) -> dict[str, bool]:
        return {"bypass": True}

    monkeypatch.setattr("businessos_services.db.one", bypassing)
    with pytest.raises(RuntimeError, match="row level security"):
        async with Database(database_url, 2):
            pass


async def test_crash_is_reported_without_details(
    client: httpx.AsyncClient, org: Org, monkeypatch: pytest.MonkeyPatch
) -> None:
    async def broken(*_: object) -> None:
        raise ZeroDivisionError("secret detail")

    monkeypatch.setattr("businessos_services.insights.customer_scores", broken)
    r = await client.get("/insights/customers", headers={**org.auth, "Origin": "http://localhost:5173"})
    assert (r.status_code, r.json()) == (500, {"error": {"code": "INTERNAL", "message": "internal error"}})
    assert r.headers["access-control-allow-origin"] == "http://localhost:5173"
