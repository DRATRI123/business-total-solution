from ..config import Settings
from ..contacts import Channel
from .base import Provider
from .sandbox import SandboxProvider
from .sms import HttpSmsProvider
from .smtp import SmtpProvider
from .whatsapp import WhatsAppProvider

type Providers = dict[Channel, Provider]


def build_providers(settings: Settings) -> Providers:
    """A channel without credentials gets the sandbox."""
    return {
        "email": SmtpProvider(settings) if settings.smtp_host else SandboxProvider("email"),
        "sms": HttpSmsProvider(settings) if settings.sms_api_url else SandboxProvider("sms"),
        "whatsapp": WhatsAppProvider(settings)
        if settings.whatsapp_access_token
        else SandboxProvider("whatsapp"),
    }


async def close_providers(providers: Providers) -> None:
    for provider in providers.values():
        await provider.aclose()
