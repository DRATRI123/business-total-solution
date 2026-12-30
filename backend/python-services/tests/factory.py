"""Test data written straight to the database, the way the Rust server would leave it."""

import asyncio
import time
from dataclasses import dataclass, field
from datetime import date, timedelta
from decimal import Decimal
from typing import Any
from uuid import UUID, uuid4

import jwt
from aiosmtpd.smtp import SMTP, Envelope
from aiosmtpd.smtp import Session as SmtpSession

from businessos_services.contacts import Channel
from businessos_services.db import Database, many, maybe_one, one
from businessos_services.ids import uuid7
from businessos_services.providers.base import OutgoingMessage

JWT_SECRET = "test-secret-test-secret-test-secret-0123"


def access_token(user: UUID, organization: UUID, *, secret: str = JWT_SECRET, **claims: Any) -> str:
    body = {
        "sub": str(user),
        "org": str(organization),
        "exp": int(time.time()) + 900,
        "aud": "businessos",
        **claims,
    }
    return jwt.encode({k: v for k, v in body.items() if v is not None}, secret, algorithm="HS256")


@dataclass
class Org:
    db: Database
    id: UUID
    user: UUID
    warehouse: UUID
    walkin: UUID
    counter: int = 0
    variants: list[UUID] = field(default_factory=list)

    @property
    def auth(self) -> dict[str, str]:
        return {"Authorization": f"Bearer {access_token(self.user, self.id)}"}

    def _next(self) -> int:
        self.counter += 1
        return self.counter

    async def run(self, query: Any, params: Any = None) -> None:
        async with self.db.tenant(self.id) as conn:
            await conn.execute(query, params)

    async def rows(self, query: Any, params: Any = None) -> list[dict[str, Any]]:
        async with self.db.tenant(self.id) as conn:
            return await many(conn, query, params)

    async def retire(self) -> None:
        """Workers of later tests see every organization, so leave them nothing to do."""
        await self.run("UPDATE campaigns SET status = 'cancelled' WHERE status IN ('scheduled', 'sending')")

    async def user_with(self, *permissions: str) -> dict[str, str]:
        user, role = uuid7(), uuid7()
        async with self.db.tenant(self.id) as conn:
            await conn.execute(
                "INSERT INTO roles (id, organization_id, name, permissions) VALUES (%s,%s,%s,%s)",
                (role, self.id, f"role {role}", list(permissions)),
            )
            await conn.execute(
                "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id)"
                " VALUES (%s,%s,%s,'U','x',%s)",
                (user, self.id, f"{user}@example.com", role),
            )
        return {"Authorization": f"Bearer {access_token(user, self.id)}"}

    async def customer(self, name: str = "Asha", **columns: Any) -> UUID:
        n, party = self._next(), uuid7()
        values = {
            "customer_type": "retailer",
            "state_code": "27",
            "status": "approved",
            "email": f"c{n}.{party.hex[-6:]}@example.com",
            "phone": f"9{party.int % 10**9:09d}",
            "email_opt_in": True,
            "sms_opt_in": True,
            "whatsapp_opt_in": True,
            "contact_person": None,
            "territory_id": None,
            **columns,
        }
        await self.run(
            "INSERT INTO parties (id, organization_id, kind, code, name, customer_type, state_code, status, email,"
            " phone, email_opt_in, sms_opt_in, whatsapp_opt_in, contact_person, territory_id)"
            " VALUES (%(id)s, %(org)s, 'customer', %(code)s, %(name)s, %(customer_type)s, %(state_code)s,"
            " %(status)s, %(email)s, %(phone)s, %(email_opt_in)s, %(sms_opt_in)s, %(whatsapp_opt_in)s,"
            " %(contact_person)s, %(territory_id)s)",
            {"id": party, "org": self.id, "code": f"C{n:05d}", "name": name, **values},
        )
        return party

    async def variant(self, name: str = "Syrup", category: UUID | None = None) -> UUID:
        product, variant = uuid7(), uuid7()
        async with self.db.tenant(self.id) as conn:
            await conn.execute(
                "INSERT INTO products (id, organization_id, name, category_id, gst_rate) VALUES (%s,%s,%s,%s,12)",
                (product, self.id, name, category),
            )
            await conn.execute(
                "INSERT INTO product_variants (id, organization_id, product_id, sku, sale_price)"
                " VALUES (%s,%s,%s,%s,100)",
                (variant, self.id, product, f"SKU{self._next()}"),
            )
        return variant

    async def category(self, name: str, parent: UUID | None = None) -> UUID:
        category = uuid7()
        await self.run(
            "INSERT INTO categories (id, organization_id, parent_id, name) VALUES (%s,%s,%s,%s)",
            (category, self.id, parent, name),
        )
        return category

    async def today(self) -> date:
        rows = await self.rows("SELECT (now() AT TIME ZONE 'Asia/Kolkata')::date AS d")
        found: date = rows[0]["d"]
        return found

    async def sale(
        self, customer: UUID, variant: UUID, days_ago: int, quantity: str = "1", total: str = "100"
    ) -> UUID:
        """An invoice with one line. Returns the invoice line id."""
        n, order, invoice, line = self._next(), uuid7(), uuid7(), uuid7()
        day = await self.today() - timedelta(days=days_ago)
        zero = [0] * 6
        async with self.db.tenant(self.id) as conn:
            await conn.execute(
                "INSERT INTO sales_orders (id, organization_id, order_no, channel, customer_id, warehouse_id, status,"
                " place_of_supply, subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total,"
                " round_off, grand_total, created_by, seller_registered)"
                " VALUES (%s,%s,%s,'retail',%s,%s,'invoiced','27',%s,%s,%s,%s,%s,%s,0,%s,%s,true)",
                (order, self.id, f"SO{n}", customer, self.warehouse, *zero, Decimal(total), self.user),
            )
            await conn.execute(
                "INSERT INTO invoices (id, organization_id, invoice_no, order_id, customer_id, warehouse_id,"
                " invoice_date, due_date, place_of_supply, seller, buyer, subtotal, discount_total, taxable_total,"
                " cgst_total, sgst_total, igst_total, round_off, grand_total, created_by)"
                " VALUES (%s,%s,%s,%s,%s,%s,%s,%s,'27','{}','{}',%s,%s,%s,%s,%s,%s,0,%s,%s)",
                (
                    invoice,
                    self.id,
                    f"INV{n}",
                    order,
                    customer,
                    self.warehouse,
                    day,
                    day,
                    *zero,
                    Decimal(total),
                    self.user,
                ),
            )
            await conn.execute(
                "INSERT INTO invoice_items (id, organization_id, invoice_id, line_no, variant_id, description,"
                " quantity, unit_price, price_includes_tax, discount_percent, gst_rate, discount, taxable, cgst,"
                " sgst, igst, line_total, cost, sold_short)"
                " VALUES (%s,%s,%s,1,%s,'x',%s,1,true,0,12,0,0,0,0,0,%s,0,false)",
                (line, self.id, invoice, variant, Decimal(quantity), Decimal(total)),
            )
        return line

    async def refund(self, line: UUID, quantity: str, total: str) -> None:
        note = uuid7()
        async with self.db.tenant(self.id) as conn:
            invoice = await one(
                conn,
                "SELECT i.id, i.customer_id FROM invoices i JOIN invoice_items l ON l.invoice_id = i.id"
                " WHERE l.id = %s",
                (line,),
            )
            await conn.execute(
                "INSERT INTO credit_notes (id, organization_id, credit_note_no, invoice_id, customer_id, reason,"
                " taxable_total, cgst_total, sgst_total, igst_total, round_off, grand_total, settled_on_invoice,"
                " created_by)"
                " VALUES (%s,%s,%s,%s,%s,'r',0,0,0,0,0,%s,0,%s)",
                (
                    note,
                    self.id,
                    f"CN{self._next()}",
                    invoice["id"],
                    invoice["customer_id"],
                    Decimal(total),
                    self.user,
                ),
            )
            await conn.execute(
                "INSERT INTO credit_note_items (id, organization_id, credit_note_id, invoice_item_id, quantity,"
                " restock, taxable, cgst, sgst, igst, line_total, cost)"
                " VALUES (%s,%s,%s,%s,%s,true,0,0,0,0,%s,0)",
                (uuid7(), self.id, note, line, Decimal(quantity), Decimal(total)),
            )

    async def campaign(
        self,
        channel: Channel = "email",
        *,
        rules: str = '{"all": []}',
        subject: str | None = "Hello {{name}}",
        body: str = "Dear {{name}}, offers from {{business_name}}.",
        status: str = "scheduled",
    ) -> UUID:
        segment, campaign = uuid7(), uuid7()
        if channel == "whatsapp" and subject == "Hello {{name}}":
            subject = "diwali_offer:en"
        if channel == "sms" and subject == "Hello {{name}}":
            subject = None
        async with self.db.tenant(self.id) as conn:
            await conn.execute(
                "INSERT INTO segments (id, organization_id, name, rules, created_by) VALUES (%s,%s,%s,%s,%s)",
                (segment, self.id, f"s {segment}", rules, self.user),
            )
            await conn.execute(
                "INSERT INTO campaigns (id, organization_id, name, channel, segment_id, subject, body, status,"
                " scheduled_at, created_by) VALUES (%s,%s,'Diwali',%s,%s,%s,%s,%s,now(),%s)",
                (campaign, self.id, channel, segment, subject, body, status, self.user),
            )
        return campaign

    async def messages(self, campaign: UUID) -> list[dict[str, Any]]:
        return await self.rows(
            "SELECT * FROM campaign_messages WHERE campaign_id = %s ORDER BY id", (campaign,)
        )

    async def campaign_status(self, campaign: UUID) -> str:
        async with self.db.tenant(self.id) as conn:
            row = await maybe_one(conn, "SELECT status FROM campaigns WHERE id = %s", (campaign,))
        assert row
        return str(row["status"])

    async def suppressed(self) -> dict[tuple[str, str], str]:
        rows = await self.rows("SELECT channel, address, reason FROM suppressions")
        return {(r["channel"], r["address"]): r["reason"] for r in rows}


async def create_org(db: Database) -> Org:
    org, role, user, warehouse, walkin = (uuid7() for _ in range(5))
    async with db.tenant(org) as conn:
        await conn.execute(
            "INSERT INTO organizations (id, name, state_code, email, address) VALUES (%s,%s,'27',%s,'1 MG Road')",
            (org, "Acme Pharma", "office@acme.example"),
        )
        await conn.execute(
            "INSERT INTO roles (id, organization_id, name, permissions) VALUES (%s,%s,'Owner','{*}')",
            (role, org),
        )
        await conn.execute(
            "INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id)"
            " VALUES (%s,%s,%s,'Owner','x',%s)",
            (user, org, f"{uuid4()}@example.com", role),
        )
        await conn.execute(
            "INSERT INTO warehouses (id, organization_id, code, name, state_code) VALUES (%s,%s,'MAIN','M','27')",
            (warehouse, org),
        )
        await conn.execute(
            "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, state_code, email,"
            " email_opt_in) VALUES (%s,%s,'customer','consumer','WALKIN','Walk-in customer','27','w@example.com',true)",
            (walkin, org),
        )
    return Org(db, org, user, warehouse, walkin)


class FakeProvider:
    """Records what it is asked to send and plays back `script`: errors to raise, or None to accept."""

    name = "fake"
    sandbox = False

    def __init__(self, channel: Channel = "email", *script: BaseException | None) -> None:
        self.channel: Channel = channel
        self.script = list(script)
        self.sent: list[OutgoingMessage] = []

    async def send(self, message: OutgoingMessage) -> str | None:
        self.sent.append(message)
        outcome = self.script.pop(0) if self.script else None
        if outcome is not None:
            raise outcome
        return f"id-{message.id}"

    async def aclose(self) -> None:
        return None


class Inbox:
    """Handler of an in-process SMTP server. Set `rcpt` or `data` to make it refuse."""

    def __init__(self) -> None:
        self.recipients: list[str] = []
        self.mails: list[bytes] = []
        self.delay = 0.0
        self.rcpt: str | None = None
        self.data: str | None = None

    async def handle_RCPT(
        self, server: SMTP, session: SmtpSession, envelope: Envelope, address: str, options: list[str]
    ) -> str:
        if self.rcpt:
            return self.rcpt
        envelope.rcpt_tos.append(address)
        return "250 OK"

    async def handle_DATA(self, server: SMTP, session: SmtpSession, envelope: Envelope) -> str:
        if self.data:
            return self.data
        self.recipients += envelope.rcpt_tos
        assert isinstance(envelope.content, bytes)
        self.mails.append(envelope.content)
        await asyncio.sleep(self.delay)
        return "250 OK"
