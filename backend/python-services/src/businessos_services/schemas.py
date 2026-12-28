from datetime import date, datetime
from decimal import Decimal
from typing import Annotated, Any, Literal, Self
from uuid import UUID

from pydantic import (
    AfterValidator,
    AwareDatetime,
    BaseModel,
    ConfigDict,
    Field,
    StringConstraints,
    model_validator,
)

from . import templates
from .contacts import Channel
from .providers.whatsapp import TEMPLATE
from .segments import Rules
from .suppress import Reason

type CampaignStatus = Literal["draft", "scheduled", "sending", "completed", "cancelled", "failed"]
type MessageStatus = Literal[
    "queued", "sending", "sent", "delivered", "opened", "clicked", "bounced", "failed", "suppressed"
]
BODY_LIMIT: dict[Channel, int] = {"email": 20_000, "sms": 1_000, "whatsapp": 1_024}


def _no_nul(v: str) -> str:
    if "\x00" in v:
        raise ValueError("contains an unsupported character")
    return v


type Name = Annotated[
    str,
    StringConstraints(strip_whitespace=True, min_length=1, max_length=200),
    AfterValidator(_no_nul),
]


class Input(BaseModel):
    model_config = ConfigDict(extra="forbid")


class ErrorDetail(BaseModel):
    code: str
    message: str
    fields: dict[str, str] = {}


class ErrorBody(BaseModel):
    error: ErrorDetail


class Page[T](BaseModel):
    items: list[T]
    total: int
    page: int
    per_page: int


class SegmentInput(Input):
    name: Name
    rules: Rules


class Segment(BaseModel):
    id: UUID
    name: str
    rules: Any = Field(description='{"all": [{"field", "op", "value"}]}')
    created_by: UUID
    created_at: datetime


class PreviewRequest(Input):
    rules: Rules
    channel: Channel | None = None


class PreviewMember(BaseModel):
    party_id: UUID
    name: str


class Preview(BaseModel):
    total: int
    reachable: int = Field(description="On `channel`, or on at least one channel when none was given.")
    sample: list[PreviewMember]


class CampaignInput(Input):
    name: Name
    channel: Channel
    segment_id: UUID
    subject: Annotated[str, StringConstraints(strip_whitespace=True, max_length=200)] | None = Field(
        default=None,
        description="Email: subject line. WhatsApp: approved template name, optionally name:language."
        " SMS: DLT template id (optional).",
    )
    body: Annotated[str, AfterValidator(_no_nul)] = Field(min_length=1, max_length=20_000)

    @model_validator(mode="after")
    def _check(self) -> Self:
        self.subject = self.subject or None
        if not self.body.strip():
            raise ValueError("body: must not be blank")
        if len(self.body) > BODY_LIMIT[self.channel]:
            raise ValueError(f"body: at most {BODY_LIMIT[self.channel]} characters for {self.channel}")
        if p := templates.problem(self.body):
            raise ValueError(f"body: {p}")
        match self.channel, self.subject:
            case "email", None:
                raise ValueError("subject: required for email")
            case "email", str(subject):
                if any(ord(c) < 32 or c in "\x7f\x85\u2028\u2029" for c in subject):
                    raise ValueError("subject: must be a single line")
                if p := templates.problem(subject):
                    raise ValueError(f"subject: {p}")
            case "whatsapp", subject:
                if not TEMPLATE.fullmatch(subject or ""):
                    raise ValueError("subject: must be the approved template name, e.g. diwali_offer:en")
            case "sms", str(subject):
                if not (subject.isascii() and subject.isdigit() and 10 <= len(subject) <= 25):
                    raise ValueError("subject: must be the numeric DLT template id, or empty")
        return self


class ScheduleRequest(Input):
    scheduled_at: AwareDatetime | None = None


class CampaignStats(BaseModel):
    """`sent`, `delivered` and `opened` are cumulative: an opened message counts in all three."""

    total: int = Field(description="Recipients.")
    queued: int = Field(description="Waiting or being sent now.")
    sent: int = Field(description="Accepted by a real provider.")
    delivered: int
    opened: int
    clicked: int
    bounced: int
    failed: int
    suppressed: int = Field(description="Deliberately not sent: opt-out, suppression or cancellation.")
    simulated: int = Field(description="Handled by the sandbox. Nothing was sent.")


class Campaign(BaseModel):
    id: UUID
    name: str
    channel: Channel
    segment_id: UUID
    segment_name: str
    subject: str | None
    body: str
    status: CampaignStatus
    scheduled_at: datetime | None
    started_at: datetime | None
    completed_at: datetime | None
    failure_reason: str | None
    created_by: UUID
    created_at: datetime
    updated_at: datetime
    stats: CampaignStats
    sandbox: bool = Field(description="True when messages were, or now would be, only simulated.")


class Message(BaseModel):
    id: UUID
    campaign_id: UUID
    party_id: UUID
    party_name: str
    recipient: str
    status: MessageStatus
    sandbox: bool
    attempts: int
    next_attempt_at: datetime | None = Field(description="Only while queued.")
    provider_message_id: str | None
    last_error: str | None
    sent_at: datetime | None
    updated_at: datetime


class SuppressionInput(Input):
    channel: Channel
    address: Annotated[str, StringConstraints(min_length=1, max_length=254)]
    reason: Reason = "manual"


class Suppression(BaseModel):
    id: UUID
    channel: Channel
    address: str
    reason: Reason
    created_at: datetime


class ProviderInfo(BaseModel):
    channel: Channel
    provider: str
    configured: bool
    sandbox: bool
    webhook_configured: bool = Field(description="Whether delivery events can be received.")


class CustomerScore(BaseModel):
    party_id: UUID
    name: str
    customer_type: str
    last_purchase_date: date
    recency_days: int
    frequency: int = Field(description="Purchases, without fully returned invoices.")
    monetary: Decimal = Field(description="Invoices less credit notes.")
    r: int | None = Field(description="1 (worst) to 5. Null with fewer than 5 customers.")
    f: int | None
    m: int | None
    group: Literal["champion", "loyal", "new", "at_risk", "lost", "regular"] | None


class RepeatPurchase(BaseModel):
    party_id: UUID
    name: str
    customer_type: str
    purchase_count: int = Field(description="Distinct days with a purchase.")
    last_purchase_date: date
    median_interval_days: float
    due_date: date
    overdue_days: int = Field(description="Negative while the due date is still ahead.")
    likely_lapsed: bool = Field(description="Silent for more than three usual intervals.")


class RepeatPurchasePage(Page[RepeatPurchase]):
    insufficient_data_count: int = Field(description="Buyers with fewer than 3 purchases: not judged.")


class DemandForecast(BaseModel):
    variant_id: UUID
    sku: str
    product_name: str
    variant_name: str
    unit: str
    forecast_quantity: Decimal | None = Field(description="Total over the period. Null without enough data.")
    method: Literal["seasonal_naive", "moving_average", "exponential_smoothing"] | None
    backtest_error_percent: Decimal | None = Field(
        description="Weighted absolute error over past periods of the same length. Null if those had no sales."
    )
    backtest_periods: int
    history_weeks: int
    insufficient_data: bool
    reason: str | None


class DemandForecastPage(Page[DemandForecast]):
    days: int
    as_of: date
