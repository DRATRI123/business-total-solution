from dataclasses import dataclass, field
from typing import Literal, Protocol
from uuid import UUID

from ..contacts import Channel


@dataclass(frozen=True)
class OutgoingMessage:
    id: UUID
    channel: Channel
    recipient: str
    text: str
    subject: str | None = None
    """Email: rendered subject. WhatsApp: template name[:language]. SMS: DLT template id."""
    parameters: list[str] = field(default_factory=list)
    business_name: str = ""
    business_address: str | None = None
    reply_to: str | None = None
    unsubscribe_url: str | None = None
    reference: str = ""
    """Signed token that providers echo in delivery events; it names the tenant and the message."""


class PermanentError(Exception):
    """The provider refused this message; sending it again cannot help."""

    def __init__(
        self,
        message: str,
        *,
        bounced: bool = False,
        suppress: Literal["bounced", "unsubscribed"] | None = None,
    ) -> None:
        super().__init__(message)
        self.bounced, self.suppress = bounced, suppress


class TransientError(Exception):
    """The provider certainly did not accept the message; it is safe to send it again later."""

    def __init__(self, message: str, *, retry_after: float | None = None) -> None:
        super().__init__(message)
        self.retry_after = retry_after


class UnknownOutcomeError(Exception):
    """The connection broke after the message was handed over. It may have been sent: never resend."""


class Provider(Protocol):
    name: str
    channel: Channel
    sandbox: bool

    async def send(self, message: OutgoingMessage) -> str | None:
        """Returns the provider's message id. Raises one of the errors above."""

    async def aclose(self) -> None: ...
