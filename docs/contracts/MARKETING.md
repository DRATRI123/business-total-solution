# Marketing service contract (Agent 08, `backend/python-services`)

FastAPI under `/api/marketing/v1`, same access token (HS256, `aud` = `businessos`, claims `sub`, `org`), same `ErrorBody`.
Permissions are read from `roles.permissions` on each request. Every transaction first runs
`set_config('app.org_id', <org>, true)`. It writes only the tables in `0002_marketing.sql` and never touches money or stock.

| Route | Body → Response | Permission |
|---|---|---|
| GET, POST `/segments`; PUT, DELETE `/segments/{id}` | `{name, rules}` → Segment | marketing.read / manage |
| POST `/segments/preview` | `{rules, channel?}` → `{total, reachable, sample:[{party_id,name}]}` | marketing.read |
| GET, POST `/campaigns`; GET, PUT `/campaigns/{id}` | `{name, channel, segment_id, subject?, body}` → Campaign | marketing.read / manage |
| POST `/campaigns/{id}/schedule` | `{scheduled_at?}` (null = now) → Campaign | marketing.manage |
| POST `/campaigns/{id}/cancel` | → Campaign | marketing.manage |
| GET `/campaigns/{id}/messages?status=` | page of messages | marketing.read |
| GET, POST `/suppressions`; DELETE `/suppressions/{id}` | `{channel, address, reason}` | marketing.manage |
| GET `/insights/repeat-purchase` | customers due for a reorder, from their purchase intervals | marketing.read |
| GET `/insights/customers` | RFM (recency, frequency, monetary) scores | marketing.read |
| GET `/insights/demand-forecast?days=` | per-variant demand forecast with the method used and data sufficiency | reports.read |
| GET, POST `/unsubscribe/{token}` | public; signed token; GET shows a page, POST (also RFC 8058 one-click) unsubscribes | public |
| POST `/webhooks/{provider}` | signature-verified delivery events | public |
| GET `/providers` | per channel: configured or sandbox | marketing.read |

Lists return `Page` (`items,total,page,per_page`). Campaign = columns of `campaigns` + `segment_name` +
`stats {total,queued,sent,delivered,opened,clicked,bounced,failed,suppressed,simulated}` + `sandbox`.

**Rules**: `{"all": [{"field","op","value"}]}`. Fields: `customer_type, state_code, territory_id, last_purchase_days,
order_count, total_spent, bought_variant_id, bought_category_id, created_days`. Ops: `eq, ne, in, gte, lte`. Never string-built SQL.

**Sending**: only approved customers with an address **and** that channel's opt-in, minus suppressions, checked again at
send time. A worker claims due messages with `FOR UPDATE SKIP LOCKED`, retries transient errors with backoff, max 5.
Without provider credentials the sandbox adapter records `sandbox = true` and sends nothing; the API and UI must say so.

**Simulated is not sent.** Sandbox messages count only in `stats.simulated`.

**`subject`** by channel: email subject (required); WhatsApp approved template, `name:lang` (required); SMS numeric DLT template id (optional).

**Delivery is at most once.** If the outcome of a provider call is unknown the message becomes `failed` and is not resent.

**STOP without a quoted message** applies to the organization that last messaged the number (one sender number serves all).

`GET /webhooks/whatsapp` answers Meta's verification handshake. Exact response shapes: `/api/marketing/v1/openapi.json`.
