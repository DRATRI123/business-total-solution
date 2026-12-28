# BusinessOS marketing services

Two processes over the shared PostgreSQL database. Contract: `docs/contracts/MARKETING.md`.

| Command | What it does |
|---|---|
| `uv run marketing-api` | HTTP API under `/api/marketing/v1`, port 8090, `GET /health`, OpenAPI at `/api/marketing/v1/openapi.json` |
| `uv run marketing-worker` | Starts due campaigns and sends messages. Without it nothing is ever sent. |

## Setup
Python 3.13 and [uv](https://docs.astral.sh/uv/). The database must already be migrated (`businessos-server migrate`).
```
uv sync
uv run --env-file ../../.env marketing-api
uv run --env-file ../../.env marketing-worker
```
Give both processes the same environment, or the API will report the wrong sandbox mode.

Checks: `uv run ruff check && uv run ruff format --check && uv run mypy && uv run pytest`. The tests create and drop their
own database next to the one in `TEST_DATABASE_URL` (default: the local development URL); the role needs `CREATEDB`.

## Environment
Shared with the Rust server: `DATABASE_URL`, `JWT_SECRET` (32+ characters), `ALLOWED_ORIGINS`, `DB_MAX_CONNECTIONS`.
Both processes refuse to start on a weak secret, a half-configured provider or a database role that bypasses row level security.

| Variable | Default | |
|---|---|---|
| `MARKETING_BIND_ADDR` | `127.0.0.1:8090` | |
| `MARKETING_PUBLIC_URL` | | Public https origin that routes to this API. Required for real email (unsubscribe links). |
| `MARKETING_LINK_SECRET` | derived from `JWT_SECRET` | Set it in production: rotating it breaks unsubscribe links already sent. |
| `DEFAULT_COUNTRY_CODE` | `91` | For phone numbers without one |
| `SMTP_HOST`, `SMTP_FROM` | | Both plus `MARKETING_PUBLIC_URL` switch real email on |
| `SMTP_PORT`, `SMTP_SECURITY` | `587`, `starttls` | `tls` for port 465; `none` for localhost only |
| `SMTP_USERNAME`, `SMTP_PASSWORD` | | |
| `WHATSAPP_ACCESS_TOKEN`, `WHATSAPP_PHONE_NUMBER_ID` | | Switch real WhatsApp on |
| `WHATSAPP_API_VERSION` | `v23.0` | |
| `WHATSAPP_APP_SECRET`, `WHATSAPP_VERIFY_TOKEN` | | Webhook |
| `SMS_API_URL` | | Switches real SMS on |
| `SMS_API_KEY`, `SMS_SENDER_ID`, `SMS_DLT_ENTITY_ID`, `SMS_DLT_TEMPLATE_ID` | | |
| `SMS_FORMAT`, `SMS_HEADERS`, `SMS_PAYLOAD`, `SMS_MESSAGE_ID_PATH` | JSON, bearer key | Request shape, see below |
| `EMAIL_WEBHOOK_SECRET`, `SMS_WEBHOOK_SECRET` | | Delivery events |
| `EMAIL_`, `WHATSAPP_`, `SMS_RATE_PER_SECOND` | `1`, `10`, `5` | Per worker process |
| `PROVIDER_TIMEOUT_SECONDS`, `WORKER_CONCURRENCY`, `WORKER_POLL_SECONDS`, `WORKER_STUCK_AFTER_SECONDS`, `WORKER_RETRY_BASE_SECONDS` | `30`, `4`, `5`, `600`, `30` | |

## Sending
**Sandbox.** A channel without credentials simulates: `sandbox = true`, nothing leaves the process, no `sent_at`, and the
campaign counts it as `simulated`, never as sent or delivered.

**At most once.** The claim is committed before the provider is called. After a crash or a connection lost mid-transfer nobody
knows whether the message went out, so it becomes `failed` ("outcome unknown") and is not resent. A later delivery event
corrects it. Errors that prove the message was not accepted are retried after 30 s, 2, 8 and 32 min, five attempts in all.

**Consent** (approved customer, opt-in for the channel, unchanged address, not suppressed) is checked when the campaign
starts and again in the transaction that claims each message. Customers sharing an address get one message. The segment is
evaluated when the campaign starts, not when it is scheduled.

**Text.** Only `{{name}}`, `{{contact_person}}` and `{{business_name}}`. A missing contact person becomes the name.

**Segments.** `last_purchase_days` never matches customers who have not bought; use `order_count eq 0` for them.
Categories include their subcategories. Amounts are invoices less credit notes; fully returned invoices are not purchases.

## Providers
One account per channel serves all organizations of a deployment; the organization's name is the email display name and
its email address the Reply-To.

- **Email.** Any SMTP submission server. *Gmail*: host `smtp.gmail.com`, two-step verification on, an app password as
  `SMTP_PASSWORD`, `SMTP_FROM` equal to the account. Gmail has low daily limits and is not made for bulk mail; use a
  transactional service in production, with SPF, DKIM and DMARC for the sender domain.
- **WhatsApp Business Cloud API.** Marketing needs a template approved by Meta. The campaign's `subject` is the template
  name with optional language (`diwali_offer:en`). `body` is a copy of the approved text in which `{{1}}`, `{{2}}`… are
  replaced by our variables in the same order; it is what fills the parameters. Only body parameters are supported.
  Webhook: `/api/marketing/v1/webhooks/whatsapp`, fields `messages` and `user_preferences`.
- **SMS.** One POST per message to any gateway. `SMS_PAYLOAD` and `SMS_HEADERS` are JSON objects with the placeholders
  `{to}` (+91…), `{to_digits}`, `{text}`, `{sender_id}`, `{api_key}`, `{dlt_entity_id}`, `{dlt_template_id}`,
  `{reference}`. In India the header, entity and template must be registered on a DLT platform and the text must match the
  template. The campaign's `subject` overrides `SMS_DLT_TEMPLATE_ID`. Set `SMS_MESSAGE_ID_PATH` if the gateway reports
  errors with status 200.

**Email and SMS events**: `POST /webhooks/email` or `/webhooks/sms` with
`{"events": [{"event", "reference"?, "message_id"?, "address"?, "detail"?}]}`, headers `X-Timestamp` (unix seconds, within
5 minutes) and `X-Signature: sha256=<hex HMAC-SHA256 of "timestamp.body">`. `event` is one of `sent, delivered, opened,
clicked, hard_bounce, soft_bounce, failed, complaint, unsubscribed`. This is our own format: a provider that posts another
one needs a small relay. `address` only serves an `unsubscribed` event that names no message.

**STOP without a quoted message** is applied to the organization that messaged that number last, because the sender
number is shared.

## Insights
- Repeat purchase: median gap between purchase days, from three purchases on.
- Customers: RFM fifths by rank. No scores with fewer than five customers.
- Demand forecast: moving average, exponential smoothing or same weeks last year, whichever had the smallest error when
  predicting past periods of the same length. The reported error belongs to the winner and is therefore slightly
  optimistic. Without enough history it says `insufficient_data`. It forecasts sales, so stock-outs look like low demand.

## Before production
Provider accounts and approvals above, https in front of the API, `MARKETING_LINK_SECRET`, at least one supervised worker,
webhooks configured (otherwise bounces and STOP replies are never seen), and a test campaign to your own addresses. The
adapters have been tested against local servers and mocks only, never against Meta, Gmail or an SMS gateway.
