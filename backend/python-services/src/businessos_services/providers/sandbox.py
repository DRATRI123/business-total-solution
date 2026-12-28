from ..contacts import Channel
from .base import OutgoingMessage


class SandboxProvider:
    """Used while a channel has no credentials. Nothing leaves this process."""

    name = "sandbox"
    sandbox = True

    def __init__(self, channel: Channel) -> None:
        self.channel: Channel = channel

    async def send(self, message: OutgoingMessage) -> str | None:
        return None

    async def aclose(self) -> None:
        return None
