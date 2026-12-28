import json
from typing import Literal, Self
from urllib.parse import urlsplit

from pydantic import Field, SecretStr, ValidationError, field_validator, model_validator
from pydantic_settings import BaseSettings, SettingsConfigDict

LOCAL_HOSTS = {"localhost", "127.0.0.1", "::1"}


def _require_https(url: str, name: str) -> str:
    parts = urlsplit(url)
    if parts.scheme == "https" and parts.hostname:
        return url
    if parts.scheme == "http" and parts.hostname in LOCAL_HOSTS:
        return url
    raise ValueError(f"{name} must be an https:// URL (http is accepted for localhost only)")


def _all_or_none(label: str, **group: object) -> None:
    missing = [k for k, v in group.items() if v is None]
    if missing and len(missing) < len(group):
        raise ValueError(f"{label} is partly configured, missing: {', '.join(missing)}")


class Settings(BaseSettings):
    """Read from the environment only. Shared names match backend/rust-core/src/config.rs."""

    model_config = SettingsConfigDict(env_ignore_empty=True, extra="ignore", hide_input_in_errors=True)

    database_url: SecretStr
    jwt_secret: SecretStr
    allowed_origins: str = ""
    db_max_connections: int = Field(default=10, ge=2, le=200)

    marketing_bind_addr: str = "127.0.0.1:8090"
    marketing_public_url: str | None = None
    """Public origin of this API. Unsubscribe links are built from it."""
    marketing_link_secret: SecretStr | None = None
    """Signs unsubscribe links. Set it so that rotating JWT_SECRET does not break links already sent."""
    default_country_code: str = Field(default="91", pattern=r"^[1-9][0-9]{0,2}$")

    smtp_host: str | None = None
    smtp_port: int = Field(default=587, ge=1, le=65535)
    smtp_security: Literal["starttls", "tls", "none"] = "starttls"
    smtp_username: str | None = None
    smtp_password: SecretStr | None = None
    smtp_from: str | None = None
    email_rate_per_second: float = Field(default=1.0, gt=0, le=1000)
    email_webhook_secret: SecretStr | None = None

    whatsapp_access_token: SecretStr | None = None
    whatsapp_phone_number_id: str | None = Field(default=None, pattern=r"^[0-9]+$")
    whatsapp_api_version: str = Field(default="v23.0", pattern=r"^v[0-9]+\.[0-9]+$")
    whatsapp_app_secret: SecretStr | None = None
    whatsapp_verify_token: SecretStr | None = None
    whatsapp_rate_per_second: float = Field(default=10.0, gt=0, le=1000)

    sms_api_url: str | None = None
    sms_api_key: SecretStr | None = None
    sms_sender_id: str | None = None
    sms_dlt_entity_id: str | None = Field(default=None, pattern=r"^[0-9]{10,25}$")
    sms_dlt_template_id: str | None = Field(default=None, pattern=r"^[0-9]{10,25}$")
    sms_format: Literal["json", "form"] = "json"
    sms_headers: str = '{"Authorization": "Bearer {api_key}"}'
    sms_payload: str = (
        '{"to": "{to}", "sender": "{sender_id}", "message": "{text}", "entity_id": "{dlt_entity_id}",'
        ' "template_id": "{dlt_template_id}", "reference": "{reference}"}'
    )
    sms_message_id_path: str | None = None
    """Dotted path of the message id in the gateway's JSON answer, e.g. data.0.id"""
    sms_rate_per_second: float = Field(default=5.0, gt=0, le=1000)
    sms_webhook_secret: SecretStr | None = None

    provider_timeout_seconds: float = Field(default=30.0, gt=0, le=300)
    worker_concurrency: int = Field(default=4, ge=1, le=64)
    worker_poll_seconds: float = Field(default=5.0, gt=0, le=300)
    worker_stuck_after_seconds: float = Field(default=600.0, gt=0)
    worker_retry_base_seconds: float = Field(default=30.0, ge=0, le=3600)

    @field_validator("jwt_secret", "marketing_link_secret")
    @classmethod
    def _long_secret(cls, v: SecretStr | None) -> SecretStr | None:
        if v is not None and len(v.get_secret_value().encode()) < 32:
            raise ValueError("must be at least 32 characters (openssl rand -hex 32)")
        return v

    @field_validator(
        "email_webhook_secret", "sms_webhook_secret", "whatsapp_app_secret", "whatsapp_verify_token"
    )
    @classmethod
    def _webhook_secret(cls, v: SecretStr | None) -> SecretStr | None:
        if v is not None and len(v.get_secret_value()) < 16:
            raise ValueError("must be at least 16 characters")
        return v

    @field_validator("allowed_origins")
    @classmethod
    def _no_wildcard_origin(cls, v: str) -> str:
        if "*" in v:
            raise ValueError("list exact origins, not *")
        return v

    @field_validator("sms_headers", "sms_payload")
    @classmethod
    def _json_strings(cls, v: str) -> str:
        parsed = json.loads(v)
        if not isinstance(parsed, dict):
            raise ValueError("must be a JSON object")
        return v

    @model_validator(mode="after")
    def _consistent(self) -> Self:
        if self.marketing_public_url:
            self.marketing_public_url = _require_https(
                self.marketing_public_url, "MARKETING_PUBLIC_URL"
            ).rstrip("/")
        if self.sms_api_url:
            _require_https(self.sms_api_url, "SMS_API_URL")
        # A half-filled provider is a mistake to report, not a reason to fall back to the sandbox.
        if self.smtp_host or self.smtp_from:
            _all_or_none(
                "email",
                SMTP_HOST=self.smtp_host,
                SMTP_FROM=self.smtp_from,
                MARKETING_PUBLIC_URL=self.marketing_public_url,
            )
        _all_or_none("SMTP login", SMTP_USERNAME=self.smtp_username, SMTP_PASSWORD=self.smtp_password)
        _all_or_none(
            "WhatsApp",
            WHATSAPP_ACCESS_TOKEN=self.whatsapp_access_token,
            WHATSAPP_PHONE_NUMBER_ID=self.whatsapp_phone_number_id,
        )
        if self.sms_api_url is None and (self.sms_api_key or self.sms_sender_id):
            raise ValueError("SMS is partly configured, missing: SMS_API_URL")
        if self.smtp_security == "none" and self.smtp_host and self.smtp_host not in LOCAL_HOSTS:
            raise ValueError("SMTP_SECURITY=none is accepted for localhost only")
        if self.worker_stuck_after_seconds < 3 * self.provider_timeout_seconds:
            raise ValueError("WORKER_STUCK_AFTER_SECONDS must be at least 3 times PROVIDER_TIMEOUT_SECONDS")
        return self

    @property
    def origins(self) -> list[str]:
        return [o.strip() for o in self.allowed_origins.split(",") if o.strip()]

    @property
    def link_secret(self) -> str:
        return (self.marketing_link_secret or self.jwt_secret).get_secret_value()


def load_settings() -> Settings:
    """Exits with a readable message that never contains the offending values."""
    try:
        return Settings()
    except ValidationError as e:
        problems = "\n".join(
            f"  {'.'.join(str(p) for p in err['loc']).upper() or 'configuration'}: {err['msg']}"
            for err in e.errors(include_input=False, include_url=False, include_context=False)
        )
        raise SystemExit(f"invalid configuration:\n{problems}") from None
