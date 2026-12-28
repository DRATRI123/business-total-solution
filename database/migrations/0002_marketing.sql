-- Marketing. Written by backend/python-services; schema owned by the database owner.
CREATE TABLE segments (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  name text NOT NULL,
  rules jsonb NOT NULL,               -- see docs/contracts/MARKETING.md
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, name)
);
CREATE TABLE campaigns (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  name text NOT NULL,
  channel text NOT NULL CHECK (channel IN ('email','sms','whatsapp')),
  segment_id uuid NOT NULL,
  subject text, body text NOT NULL,
  status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','scheduled','sending','completed','cancelled','failed')),
  scheduled_at timestamptz, started_at timestamptz, completed_at timestamptz,
  failure_reason text,
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  CHECK (channel <> 'email' OR subject IS NOT NULL),
  CHECK (status <> 'scheduled' OR scheduled_at IS NOT NULL),
  FOREIGN KEY (organization_id, segment_id) REFERENCES segments(organization_id, id)
);
CREATE INDEX ON campaigns (status, scheduled_at);
CREATE TABLE campaign_messages (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  campaign_id uuid NOT NULL, party_id uuid NOT NULL,
  recipient text NOT NULL,
  status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','sending','sent','delivered','opened','clicked','bounced','failed','suppressed')),
  sandbox boolean NOT NULL DEFAULT false,   -- true = never left the building
  attempts integer NOT NULL DEFAULT 0,
  next_attempt_at timestamptz NOT NULL DEFAULT now(),
  provider_message_id text, last_error text,
  sent_at timestamptz, updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, campaign_id, party_id),
  FOREIGN KEY (organization_id, campaign_id) REFERENCES campaigns(organization_id, id),
  FOREIGN KEY (organization_id, party_id) REFERENCES parties(organization_id, id)
);
CREATE INDEX ON campaign_messages (organization_id, campaign_id, status);
CREATE INDEX ON campaign_messages (organization_id, provider_message_id);
CREATE TABLE suppressions (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  channel text NOT NULL CHECK (channel IN ('email','sms','whatsapp')),
  address text NOT NULL,
  reason text NOT NULL CHECK (reason IN ('unsubscribed','bounced','complaint','manual')),
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, channel, address)
);
SELECT enable_tenant_rls('segments'), enable_tenant_rls('campaigns'), enable_tenant_rls('campaign_messages'), enable_tenant_rls('suppressions');
CREATE TRIGGER touch BEFORE UPDATE ON campaigns FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
CREATE TRIGGER touch BEFORE UPDATE ON campaign_messages FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
