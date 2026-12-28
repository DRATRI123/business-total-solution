import asyncio
import contextlib
import html
import re
from email.headerregistry import Address
from email.message import EmailMessage
from email.policy import SMTP
from email.utils import formatdate, parseaddr

import aiosmtplib

from ..config import Settings
from ..contacts import Channel, normalize_email
from .base import OutgoingMessage, PermanentError, TransientError, UnknownOutcomeError

# Long header lines stay on one line, else the email package would encode the unsubscribe URL.
_POLICY = SMTP.clone(max_line_length=998)
_CONTROL = re.compile(r"[\x00-\x1f\x7f\x85\u2028\u2029]+")
_BAD_MAILBOX = re.compile(r"5\.1\.(1|2|3|6|10)\b")


def _header(value: str) -> str:
    return _CONTROL.sub(" ", value).strip()


class SmtpProvider:
    """Any SMTP submission server: a transactional mail service, or Gmail with an app password."""

    name = "smtp"
    channel: Channel = "email"
    sandbox = False

    def __init__(self, settings: Settings) -> None:
        if not settings.smtp_host or not settings.smtp_from:
            raise ValueError("SMTP_HOST and SMTP_FROM are required")
        sender = normalize_email(parseaddr(settings.smtp_from)[1])
        if sender is None:
            raise ValueError("SMTP_FROM is not a valid address")
        self._sender = sender
        self._settings = settings

    def build(self, m: OutgoingMessage) -> EmailMessage:
        if not m.unsubscribe_url:
            raise PermanentError("marketing email needs an unsubscribe link")
        mail = EmailMessage(policy=_POLICY)
        mail["From"] = Address(display_name=_header(m.business_name), addr_spec=self._sender)
        mail["To"] = Address(addr_spec=m.recipient)
        if reply_to := normalize_email(m.reply_to):
            mail["Reply-To"] = Address(addr_spec=reply_to)
        mail["Subject"] = _header(m.subject or "")
        mail["Date"] = formatdate()
        mail["Message-ID"] = self.message_id(m)
        mail["List-Unsubscribe"] = f"<{m.unsubscribe_url}>"
        mail["List-Unsubscribe-Post"] = "List-Unsubscribe=One-Click"

        identity = ", ".join(_header(v) for v in (m.business_name, m.business_address) if v and _header(v))
        why = "You receive this because you agreed to marketing email from us."
        plain = f"{m.text}\n\n-- \n{identity}\n{why}\nUnsubscribe: {m.unsubscribe_url}\n"
        body = html.escape(m.text).replace("\r\n", "\n").replace("\n", "<br>\n")
        rich = (
            '<!doctype html><html><body style="font-family:sans-serif;line-height:1.5">'
            f'<div>{body}</div><hr><p style="font-size:12px;color:#555">{html.escape(identity)}<br>{why}<br>'
            f'<a href="{html.escape(m.unsubscribe_url)}">Unsubscribe</a></p></body></html>\n'
        )
        mail.set_content(plain, cte="quoted-printable")
        mail.add_alternative(rich, subtype="html", cte="quoted-printable")
        return mail

    def message_id(self, m: OutgoingMessage) -> str:
        return f"<{m.reference}@{self._sender.partition('@')[2]}>"

    async def send(self, m: OutgoingMessage) -> str | None:
        try:
            data = self.build(m).as_bytes()
        except (ValueError, IndexError) as e:
            raise PermanentError(f"cannot build the message: {e}") from e

        s = self._settings
        client = aiosmtplib.SMTP(
            hostname=s.smtp_host,
            port=s.smtp_port,
            username=s.smtp_username,
            password=s.smtp_password.get_secret_value() if s.smtp_password else None,
            use_tls=s.smtp_security == "tls",
            start_tls=s.smtp_security == "starttls",
            timeout=s.provider_timeout_seconds,
        )
        try:
            await self._handshake(client, m.recipient)
            await self._transfer(client, data)
            with contextlib.suppress(aiosmtplib.SMTPException, OSError, TimeoutError):
                await client.quit(timeout=5)
        finally:
            client.close()
        return self.message_id(m)

    async def _handshake(self, client: aiosmtplib.SMTP, recipient: str) -> None:
        """Up to here the server has no message, so every connection problem may be retried."""
        try:
            async with asyncio.timeout(self._settings.provider_timeout_seconds):
                await client.connect()
                await client.mail(self._sender)
                await client.rcpt(recipient)
        except aiosmtplib.SMTPAuthenticationError as e:
            # A wrong password is ours to fix, not a reason to give up on the recipient at once.
            raise TransientError(f"SMTP login refused ({e.code})") from e
        except aiosmtplib.SMTPResponseException as e:
            raise self._refused(e.code, e.message) from e
        except (aiosmtplib.SMTPException, OSError, TimeoutError) as e:
            raise TransientError(f"SMTP connection failed ({type(e).__name__})") from e

    async def _transfer(self, client: aiosmtplib.SMTP, data: bytes) -> None:
        try:
            async with asyncio.timeout(self._settings.provider_timeout_seconds):
                await client.data(data)
        except aiosmtplib.SMTPResponseException as e:
            if e.code < 400:
                raise UnknownOutcomeError(f"unexpected SMTP answer {e.code}") from e
            raise self._refused(e.code, e.message) from e
        except (aiosmtplib.SMTPException, OSError, TimeoutError) as e:
            raise UnknownOutcomeError(f"SMTP connection lost during transfer ({type(e).__name__})") from e

    @staticmethod
    def _refused(code: int, message: str) -> PermanentError | TransientError:
        text = f"SMTP {code}: {_header(message)[:300]}"
        if code < 500:
            return TransientError(text)
        # Other 5xx answers can be about our reputation or content; only a dead mailbox is suppressed.
        dead = _BAD_MAILBOX.search(message) is not None
        return PermanentError(text, bounced=dead, suppress="bounced" if dead else None)

    async def aclose(self) -> None:
        return None
