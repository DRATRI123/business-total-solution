"""Segment rules: a small whitelisted language compiled to parameterised SQL."""

from collections.abc import Callable
from dataclasses import dataclass
from decimal import Decimal, InvalidOperation
from typing import Any, Literal, Self
from uuid import UUID

from psycopg import sql
from psycopg.types.json import Jsonb
from pydantic import BaseModel, ConfigDict, Field, StrictInt, StrictStr, model_validator

from .contacts import Channel, normalize
from .db import Conn, many
from .purchases import CUSTOMERS, METRICS, NET_INVOICES, NET_LINES, TODAY

type Operator = Literal["eq", "ne", "in", "gte", "lte"]
type FieldName = Literal[
    "customer_type",
    "state_code",
    "territory_id",
    "last_purchase_days",
    "order_count",
    "total_spent",
    "bought_variant_id",
    "bought_category_id",
    "created_days",
]

CUSTOMER_TYPES = {"consumer", "retailer", "wholesaler", "distributor", "dealer", "doctor", "institution"}


def _customer_type(v: str | int) -> str:
    if v not in CUSTOMER_TYPES:
        raise ValueError(f"must be one of {', '.join(sorted(CUSTOMER_TYPES))}")
    return str(v)


def _state_code(v: str | int) -> str:
    if not isinstance(v, str) or len(v) != 2 or not (v.isascii() and v.isdigit()):
        raise ValueError("must be a two-digit GST state code")
    return v


def _uuid(v: str | int) -> UUID:
    try:
        return UUID(str(v))
    except ValueError:
        raise ValueError("must be a UUID") from None


def _count(v: str | int) -> int:
    if not isinstance(v, int) or not 0 <= v <= 1_000_000:
        raise ValueError("must be a whole number between 0 and 1000000")
    return v


def _money(v: str | int) -> Decimal:
    try:
        d = Decimal(v)
    except InvalidOperation:
        raise ValueError('must be a decimal string such as "1500.00"') from None
    if not d.is_finite() or abs(d) >= Decimal("1e14"):
        raise ValueError("is out of range")
    return d


@dataclass(frozen=True)
class _Field:
    parse: Callable[[str | int], Any]
    operators: frozenset[Operator]
    column: sql.SQL
    pg_type: sql.SQL


_SET: frozenset[Operator] = frozenset({"eq", "ne", "in"})
_NUMBER: frozenset[Operator] = frozenset({"eq", "ne", "gte", "lte"})
_BOUGHT_VARIANT = sql.SQL("b.variant_id")
_BOUGHT_CATEGORY = sql.SQL("pr.category_id")

_FIELDS: dict[FieldName, _Field] = {
    "customer_type": _Field(_customer_type, _SET, sql.SQL("p.customer_type"), sql.SQL("text")),
    "state_code": _Field(_state_code, _SET, sql.SQL("p.state_code"), sql.SQL("text")),
    "territory_id": _Field(_uuid, _SET, sql.SQL("p.territory_id"), sql.SQL("uuid")),
    "last_purchase_days": _Field(
        _count, _NUMBER, sql.SQL("(today.today - m.last_purchase)"), sql.SQL("integer")
    ),
    "order_count": _Field(_count, _NUMBER, sql.SQL("coalesce(m.order_count, 0)"), sql.SQL("bigint")),
    "total_spent": _Field(_money, _NUMBER, sql.SQL("coalesce(m.total_spent, 0)"), sql.SQL("numeric")),
    "created_days": _Field(
        _count,
        _NUMBER,
        sql.SQL("(today.today - (p.created_at AT TIME ZONE today.timezone)::date)"),
        sql.SQL("integer"),
    ),
    "bought_variant_id": _Field(_uuid, _SET, _BOUGHT_VARIANT, sql.SQL("uuid")),
    "bought_category_id": _Field(_uuid, _SET, _BOUGHT_CATEGORY, sql.SQL("uuid")),
}
_COMPARE: dict[Operator, sql.SQL] = {"eq": sql.SQL("="), "gte": sql.SQL(">="), "lte": sql.SQL("<=")}


class Rule(BaseModel):
    model_config = ConfigDict(extra="forbid")

    field: FieldName
    op: Operator
    value: StrictStr | StrictInt | list[StrictStr | StrictInt]

    @model_validator(mode="after")
    def _check(self) -> Self:
        spec = _FIELDS[self.field]
        if self.op not in spec.operators:
            raise ValueError(f"{self.field} does not support {self.op}")
        if (self.op == "in") != isinstance(self.value, list):
            raise ValueError("a list value goes with the operator 'in', and only with it")
        if isinstance(self.value, list) and not 1 <= len(self.value) <= 100:
            raise ValueError("needs 1 to 100 values")
        self.parsed()
        return self

    def parsed(self) -> list[Any]:
        parse = _FIELDS[self.field].parse
        return [parse(v) for v in (self.value if isinstance(self.value, list) else [self.value])]


class Rules(BaseModel):
    """All rules must match. An empty list means every approved customer."""

    model_config = ConfigDict(extra="forbid")

    all: list[Rule] = Field(max_length=20)

    def json_value(self) -> Jsonb:
        return Jsonb(self.model_dump(mode="json"))


def _compile_rule(rule: Rule) -> tuple[sql.Composable, Any]:
    spec, values = _FIELDS[rule.field], rule.parsed()
    if rule.field in ("bought_variant_id", "bought_category_id"):
        if rule.field == "bought_category_id":
            matches = sql.SQL(
                "pr.category_id IN (WITH RECURSIVE tree AS ("
                "SELECT id FROM categories WHERE id = ANY(%s::uuid[])"
                " UNION SELECT c.id FROM categories c JOIN tree ON c.parent_id = tree.id) SELECT id FROM tree)"
            )
        else:
            matches = sql.SQL("b.variant_id = ANY(%s::uuid[])")
        return sql.SQL(
            "{negate} EXISTS (SELECT 1 FROM net_lines b JOIN net_invoices bi ON bi.id = b.invoice_id"
            " JOIN product_variants v ON v.id = b.variant_id JOIN products pr ON pr.id = v.product_id"
            " WHERE bi.customer_id = p.id AND b.quantity > 0 AND {matches})"
        ).format(negate=sql.SQL("NOT" if rule.op == "ne" else ""), matches=matches), values
    if rule.op == "in":
        return sql.SQL("{} = ANY(%s::{}[])").format(spec.column, spec.pg_type), values
    if rule.op == "ne":
        return sql.SQL("{} IS DISTINCT FROM %s::{}").format(spec.column, spec.pg_type), values[0]
    return sql.SQL("{} {} %s::{}").format(spec.column, _COMPARE[rule.op], spec.pg_type), values[0]


def compile_rules(rules: Rules) -> tuple[sql.Composed, list[Any]]:
    conditions: list[sql.Composable] = [CUSTOMERS]
    params: list[Any] = []
    for rule in rules.all:
        condition, param = _compile_rule(rule)
        conditions.append(condition)
        params.append(param)
    query = sql.SQL(
        "WITH {ctes} SELECT p.id, p.name, p.email, p.phone,"
        " p.email_opt_in, p.sms_opt_in, p.whatsapp_opt_in"
        " FROM parties p CROSS JOIN today LEFT JOIN metrics m ON m.customer_id = p.id"
        " WHERE {where} ORDER BY p.id"
    ).format(
        ctes=sql.SQL(",").join([TODAY, NET_LINES, NET_INVOICES, METRICS]),
        where=sql.SQL(" AND ").join(conditions),
    )
    return query, params


@dataclass(frozen=True)
class Member:
    id: UUID
    name: str
    addresses: dict[Channel, str | None]
    """The raw address per channel, None without that channel's opt-in."""


async def members(conn: Conn, rules: Rules) -> list[Member]:
    query, params = compile_rules(rules)
    return [
        Member(
            r["id"],
            r["name"],
            {
                "email": r["email"] if r["email_opt_in"] else None,
                "sms": r["phone"] if r["sms_opt_in"] else None,
                "whatsapp": r["phone"] if r["whatsapp_opt_in"] else None,
            },
        )
        for r in await many(conn, query, params)
    ]


async def reachable(
    conn: Conn, people: list[Member], channel: Channel, country_code: str
) -> list[tuple[Member, str]]:
    """Opted in, valid address, not suppressed. An address shared by several customers counts once."""
    rows = await many(conn, "SELECT address FROM suppressions WHERE channel = %s", (channel,))
    seen: set[str] = {r["address"] for r in rows}
    result = []
    for person in people:
        address = normalize(channel, person.addresses[channel], country_code)
        if address is not None and address not in seen:
            seen.add(address)
            result.append((person, address))
    return result
