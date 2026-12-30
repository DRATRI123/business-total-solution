-- Customer money that is not tied to an invoice (receipts on account, credit notes above the
-- amount due) can be applied to a later invoice or refunded. payment_allocations keeps recording
-- receipt -> invoice; this table records the two other uses. Neither use changes the journal
-- except the refund payment itself.
CREATE TABLE advance_uses (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  from_payment_id uuid,
  from_credit_note_id uuid,
  invoice_id uuid,
  refund_payment_id uuid,
  amount numeric(18,2) NOT NULL CHECK (amount > 0),
  created_by uuid NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK (num_nonnulls(from_payment_id, from_credit_note_id) = 1),
  CHECK (num_nonnulls(invoice_id, refund_payment_id) = 1),
  FOREIGN KEY (organization_id, from_payment_id) REFERENCES payments(organization_id, id),
  FOREIGN KEY (organization_id, from_credit_note_id) REFERENCES credit_notes(organization_id, id),
  FOREIGN KEY (organization_id, invoice_id) REFERENCES invoices(organization_id, id),
  FOREIGN KEY (organization_id, refund_payment_id) REFERENCES payments(organization_id, id)
);
CREATE INDEX ON advance_uses (organization_id, from_payment_id) WHERE from_payment_id IS NOT NULL;
CREATE INDEX ON advance_uses (organization_id, from_credit_note_id) WHERE from_credit_note_id IS NOT NULL;
CREATE INDEX ON advance_uses (organization_id, invoice_id) WHERE invoice_id IS NOT NULL;
SELECT enable_tenant_rls('advance_uses');
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON advance_uses FOR EACH ROW EXECUTE FUNCTION forbid_change();

-- What the credit note took off its own invoice; the rest is the customer's advance.
ALTER TABLE credit_notes ADD COLUMN settled_on_invoice numeric(18,2) NOT NULL DEFAULT 0
  CHECK (settled_on_invoice BETWEEN 0 AND grand_total);
ALTER TABLE credit_notes ALTER COLUMN settled_on_invoice DROP DEFAULT;

-- GST registration is per state. NULL = the organization's own registration, same state only.
ALTER TABLE warehouses ADD COLUMN gstin text CHECK (gstin ~ '^[0-9]{2}[A-Z0-9]{13}$'),
  ADD CHECK (gstin IS NULL OR left(gstin, 2) = state_code);
